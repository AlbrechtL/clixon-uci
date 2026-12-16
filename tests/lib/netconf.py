"""A minimal NETCONF 1.0 client over any command's stdin/stdout:
clixon_netconf in the dev container, "ssh -s ... netconf" on a device.

Base 1.0 framing (]]>]]>) only: the hello offers just
urn:ietf:params:netconf:base:1.0, so the server stays with it.
"""

import re
import select
import subprocess

EOM = b"]]>]]>"
BASE = "urn:ietf:params:xml:ns:netconf:base:1.0"
HELLO = (
    f'<hello xmlns="{BASE}"><capabilities>'
    "<capability>urn:ietf:params:netconf:base:1.0</capability>"
    "</capabilities></hello>"
)


class RpcError(Exception):
    pass


class Netconf:
    def __init__(self, argv, timeout=10):
        self.proc = subprocess.Popen(
            argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL
        )
        self.timeout = timeout
        self.buf = b""
        self.message_id = 0
        self.server_hello = self._read()
        self._write(HELLO)

    def _write(self, text):
        self.proc.stdin.write(text.encode() + EOM)
        self.proc.stdin.flush()

    def _read(self):
        while EOM not in self.buf:
            ready, _, _ = select.select([self.proc.stdout], [], [], self.timeout)
            if not ready:
                raise TimeoutError(f"no NETCONF reply within {self.timeout}s: {self.buf!r}")
            chunk = self.proc.stdout.read1(65536)
            if not chunk:
                raise EOFError(f"NETCONF session closed: {self.buf!r}")
            self.buf += chunk
        message, self.buf = self.buf.split(EOM, 1)
        return message.decode()

    def rpc(self, body):
        """Sends <rpc>body</rpc> and returns the reply. Raises RpcError on
        an rpc-error."""
        self.message_id += 1
        self._write(f'<rpc xmlns="{BASE}" message-id="{self.message_id}">{body}</rpc>')
        reply = self._read()
        if "<rpc-error" in reply:
            raise RpcError(reply)
        return reply

    def edit_config(self, config, target="candidate"):
        return self.rpc(
            f"<edit-config><target><{target}/></target><config>{config}</config></edit-config>"
        )

    def commit(self, confirmed_timeout=None):
        if confirmed_timeout is None:
            return self.rpc("<commit/>")
        return self.rpc(
            f"<commit><confirmed/><confirm-timeout>{confirmed_timeout}</confirm-timeout></commit>"
        )

    def discard_changes(self):
        return self.rpc("<discard-changes/>")

    def get_config(self, source="running", filter_xml=None):
        f = f'<filter type="subtree">{filter_xml}</filter>' if filter_xml else ""
        return self.rpc(f"<get-config><source><{source}/></source>{f}</get-config>")

    def close(self):
        try:
            self.rpc("<close-session/>")
        except (EOFError, RpcError, BrokenPipeError):
            pass
        self.proc.kill()
        self.proc.wait()


def error_message(reply):
    m = re.search(r"<error-message[^>]*>(.*?)</error-message>", reply, re.S)
    return m.group(1) if m else reply
