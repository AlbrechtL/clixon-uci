"""Runs clixon_backend with the plugin in the dev container, against a copy
of tests/data/config. Every test starts from a fresh copy."""

import os
import subprocess
import time

import pytest

from lib.netconf import Netconf
from lib.restconf import Restconf

CONFDIR = "/tmp/uci/config"
CLIXON_CONF = "/usr/local/etc/clixon/clixon.xml"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


@pytest.fixture(scope="session")
def installed():
    """Builds and installs the plugin once per run."""
    subprocess.run([f"{ROOT}/dev/run.sh"], check=True, cwd=ROOT, stdout=subprocess.DEVNULL)


class Device:
    """The UCI side: files, the uci command, and the reload_config log."""

    confdir = CONFDIR

    def uci(self, *args, check=True):
        r = subprocess.run(
            ["uci", "-c", CONFDIR, *args], capture_output=True, text=True
        )
        if check:
            assert r.returncode == 0, f"uci {args}: {r.stderr}"
        return r.stdout.strip()

    def get(self, path):
        r = subprocess.run(["uci", "-c", CONFDIR, "-q", "get", path], capture_output=True, text=True)
        return r.stdout.strip() if r.returncode == 0 else None

    def file(self, package):
        with open(f"{CONFDIR}/{package}") as f:
            return f.read()

    def reloads(self):
        with open("/tmp/reloads") as f:
            return len(f.read().split())

    def log(self):
        with open("/tmp/backend.log") as f:
            return f.read()


@pytest.fixture
def fresh(request, installed):
    extra = request.node.get_closest_marker("extra_config")
    env = dict(os.environ)
    if extra:
        env["EXTRA_CONFIG"] = os.path.join(ROOT, "tests", "data", extra.args[0])
    subprocess.run(
        [f"{ROOT}/dev/run.sh", "--no-build"], check=True, cwd=ROOT, env=env,
        stdout=subprocess.DEVNULL,
    )


@pytest.fixture
def device(fresh):
    return Device()


@pytest.fixture
def rc(fresh):
    return Restconf("http://127.0.0.1:8080/restconf")


@pytest.fixture
def netconf_session(fresh):
    sessions = []

    def open_session():
        s = Netconf(["clixon_netconf", "-f", CLIXON_CONF])
        sessions.append(s)
        return s

    yield open_session
    for s in sessions:
        s.close()


def eventually(check, timeout=3.0, interval=0.1):
    """Retries `check` until it returns a truthy value or time runs out."""
    deadline = time.monotonic() + timeout
    while True:
        value = check()
        if value or time.monotonic() > deadline:
            return value
        time.sleep(interval)


def pytest_configure(config):
    config.addinivalue_line("markers", "extra_config(dir): more UCI files for the test")
