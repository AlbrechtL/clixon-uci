"""An OpenWrt VM in QEMU/KVM, booted by qemu/boot.sh, for tests/qemu.

The VM is reached over SSH on forwarded loopback ports. QMP snapshots
("savevm"/"loadvm" on the qcow2 overlay) put it back into a saved state in
about a second, RAM included.
"""

import json
import os
import socket
import subprocess
import time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
BOOT = os.path.join(ROOT, "qemu", "boot.sh")

SSH_OPTS = [
    "-o", "StrictHostKeyChecking=no",
    "-o", "UserKnownHostsFile=/dev/null",
    "-o", "LogLevel=ERROR",
    "-o", "BatchMode=yes",
    "-o", "ConnectTimeout=5",
]


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Qmp:
    """QEMU Machine Protocol over the VM's unix socket."""

    def __init__(self, path, timeout=60):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(timeout)
        self.sock.connect(path)
        self.file = self.sock.makefile("rwb")
        self._read()  # greeting
        self.execute("qmp_capabilities")

    def _read(self):
        while True:
            line = self.file.readline()
            if not line:
                raise EOFError("QMP closed")
            msg = json.loads(line)
            if "event" not in msg:
                return msg

    def execute(self, command, **arguments):
        req = {"execute": command}
        if arguments:
            req["arguments"] = arguments
        self.file.write(json.dumps(req).encode() + b"\n")
        self.file.flush()
        reply = self._read()
        if "error" in reply:
            raise RuntimeError(f"QMP {command}: {reply['error']}")
        return reply["return"]

    def hmp(self, command_line):
        """A human monitor command; savevm/loadvm report errors as text."""
        out = self.execute("human-monitor-command", **{"command-line": command_line})
        if out.strip():
            raise RuntimeError(f"{command_line}: {out.strip()}")

    def close(self):
        self.file.close()
        self.sock.close()


class Vm:
    def __init__(self, image, workdir):
        self.image = image
        self.workdir = workdir
        self.ports = {"ssh": free_port(), "netconf": free_port(), "http": free_port()}
        self.key = os.path.join(workdir, "id_ed25519")
        self.qmp = None

    # -- lifecycle

    def boot(self):
        os.makedirs(self.workdir, exist_ok=True)
        env = dict(
            os.environ,
            SSH_PORT=str(self.ports["ssh"]),
            NETCONF_PORT=str(self.ports["netconf"]),
            HTTP_PORT=str(self.ports["http"]),
        )
        subprocess.run([BOOT, "-d", self.image, self.workdir], check=True, env=env)
        self.qmp = Qmp(os.path.join(self.workdir, "qmp.sock"))

    def shutdown(self):
        if self.qmp:
            try:
                self.qmp.execute("quit")
            except (EOFError, OSError):
                pass
            self.qmp.close()
            self.qmp = None

    def console(self):
        try:
            with open(os.path.join(self.workdir, "console.log"), errors="replace") as f:
                return f.read()
        except FileNotFoundError:
            return ""

    def savevm(self, tag):
        self.qmp.hmp(f"savevm {tag}")

    def loadvm(self, tag):
        self.qmp.hmp(f"loadvm {tag}")

    # -- access

    def ssh_argv(self, *args, port=None):
        argv = ["ssh", *SSH_OPTS, "-p", str(port or self.ports["ssh"])]
        if os.path.exists(self.key):
            argv += ["-i", self.key]
        return argv + [*args, "root@127.0.0.1"]

    def ssh(self, command, check=True, timeout=60):
        """Runs a shell command on the VM, returns stdout."""
        r = subprocess.run(
            self.ssh_argv() + [command], capture_output=True, text=True, timeout=timeout
        )
        if check and r.returncode != 0:
            raise AssertionError(f"ssh {command!r}: exit {r.returncode}\n{r.stdout}{r.stderr}")
        return r.stdout.strip()

    def wait_for(self, command, timeout=120, interval=1.0):
        """Retries a shell command until it succeeds."""
        deadline = time.monotonic() + timeout
        last = None
        while time.monotonic() < deadline:
            try:
                r = subprocess.run(
                    self.ssh_argv() + [command], capture_output=True, text=True, timeout=15
                )
                if r.returncode == 0:
                    return r.stdout.strip()
                last = r.stderr or r.stdout
            except subprocess.TimeoutExpired as e:
                last = str(e)
            time.sleep(interval)
        raise TimeoutError(f"{command!r} did not succeed in {timeout}s: {last}")

    def install_key(self):
        """Creates a key pair and authorizes it for root. A fresh OpenWrt
        has no root password, so dropbear lets the first login in without
        one. sshd (NETCONF) allows root by key only, and reads dropbear's
        authorized_keys (clixon-uci-netconf-ssh)."""
        if not os.path.exists(self.key):
            subprocess.run(
                ["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", self.key], check=True
            )
        with open(self.key + ".pub") as f:
            pub = f.read().strip()
        self.wait_for("true")
        self.ssh(f"echo '{pub}' > /etc/dropbear/authorized_keys && chmod 600 /etc/dropbear/authorized_keys")

    def netconf_argv(self):
        return self.ssh_argv("-s", port=self.ports["netconf"]) + ["netconf"]

    def tunnel(self, remote_port):
        """Forwards a free local port to the VM's loopback:remote_port.
        Returns (local port, process)."""
        local = free_port()
        proc = subprocess.Popen(
            self.ssh_argv("-N", "-o", "ExitOnForwardFailure=yes",
                          "-L", f"{local}:127.0.0.1:{remote_port}"),
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            if proc.poll() is not None:
                raise RuntimeError("ssh tunnel exited")
            try:
                with socket.create_connection(("127.0.0.1", local), timeout=1):
                    return local, proc
            except OSError:
                time.sleep(0.2)
        proc.kill()
        raise TimeoutError("ssh tunnel did not come up")
