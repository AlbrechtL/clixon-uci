"""Tests against a real OpenWrt x86_64 in QEMU/KVM: procd, netifd, fw4,
dnsmasq and LuCI, with clixon-uci installed from its package.

The image comes from OPENWRT_IMAGE (an ext4-combined image with
clixon-uci and clixon-uci-netconf-ssh, see qemu/README.md). The VM boots
once per run; after the first boot (which names the anonymous sections) it
is saved, and every test starts from that snapshot.
"""

import os
import subprocess
import time

import pytest

from lib.netconf import Netconf
from lib.restconf import Restconf
from lib.vm import Vm

RESTCONF_PORT = 8080  # on the VM's loopback, see clixon.xml
SNAPSHOT = "clean"


def pytest_collection_modifyitems(config, items):
    reason = None
    if not os.environ.get("OPENWRT_IMAGE"):
        reason = "OPENWRT_IMAGE is not set"
    elif not (os.access("/dev/kvm", os.R_OK | os.W_OK)):
        reason = "/dev/kvm is not usable"
    if reason:
        for item in items:
            if "qemu" in item.nodeid.split("/"):
                item.add_marker(pytest.mark.skip(reason=reason))


@pytest.fixture(scope="session")
def vm(tmp_path_factory):
    vm = Vm(os.environ["OPENWRT_IMAGE"], str(tmp_path_factory.mktemp("vm")))
    vm.boot()
    try:
        vm.install_key()
        # The backend has imported UCI once the socket is there, and
        # RESTCONF answers once it is connected to the backend.
        vm.wait_for("test -S /var/run/clixon-uci.sock", timeout=120)
        vm.wait_for(
            f"wget -q -O /dev/null http://127.0.0.1:{RESTCONF_PORT}/.well-known/host-meta",
            timeout=60,
        )
        # Let first-boot work settle (uci-defaults, service reloads).
        time.sleep(5)
        vm.savevm(SNAPSHOT)
    except Exception:
        print(vm.console()[-5000:])
        vm.shutdown()
        raise
    yield vm
    vm.shutdown()


@pytest.fixture
def fresh(vm):
    """The VM as after the first boot."""
    vm.loadvm(SNAPSHOT)
    vm.wait_for("true", timeout=30, interval=0.2)
    return vm


@pytest.fixture
def rc(fresh):
    port, proc = fresh.tunnel(RESTCONF_PORT)
    yield Restconf(f"http://127.0.0.1:{port}/restconf")
    proc.kill()
    proc.wait()


@pytest.fixture
def netconf_session(fresh):
    sessions = []

    def open_session():
        s = Netconf(fresh.netconf_argv(), timeout=30)
        sessions.append(s)
        return s

    yield open_session
    for s in sessions:
        s.close()


def eventually(check, timeout=10.0, interval=0.3):
    deadline = time.monotonic() + timeout
    while True:
        value = check()
        if value or time.monotonic() > deadline:
            return value
        time.sleep(interval)
