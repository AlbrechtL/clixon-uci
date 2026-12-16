"""clixon-uci on a real OpenWrt: changes are applied by procd/netifd, and
changes made with uci or through rpcd (LuCI) show up over NETCONF and
RESTCONF."""

import json

from lib.netconf import error_message
from qemu.conftest import eventually

SYS = "openwrt-system:system"
SYS_NS = "urn:openwrt:yang:system"


def hostname_xml(name):
    return (f'<system xmlns="{SYS_NS}"><system>'
            f"<section-name>system1</section-name><hostname>{name}</hostname>"
            "</system></system>")


def test_first_boot_named_every_section(fresh, rc):
    # All anonymous sections got names at the first import ...
    # (uci show prints an anonymous section as package.@type[n].)
    for package in ("system", "firewall", "dhcp", "network", "dropbear"):
        assert "@" not in fresh.ssh(f"uci show {package} | cut -d= -f1"), package
    assert rc.data(f"data/{SYS}/system=system1")["hostname"] == "OpenWrt"
    # ... and nothing is left staged in the plugin's own delta directory.
    # (uci commit empties a delta file, it does not remove it.)
    assert fresh.ssh("find /var/run/clixon-uci/uci-delta -type f -size +0") == ""


def test_restconf_hostname_is_applied(fresh, rc):
    rc.ok("PATCH", f"data/{SYS}/system=system1", {SYS: [
        {"section-name": "system1", "hostname": "nc-test"}]})
    assert fresh.ssh("uci get system.system1.hostname") == "nc-test"
    # reload_config restarted "system", which sets the kernel's hostname.
    assert eventually(lambda: fresh.ssh("cat /proc/sys/kernel/hostname") == "nc-test")


def test_uci_cli_change_shows_up(fresh, rc):
    fresh.ssh("uci set system.system1.hostname=from-cli && uci commit system")
    assert eventually(
        lambda: rc.data(f"data/{SYS}/system=system1").get("hostname") == "from-cli")


def test_rpcd_change_shows_up(fresh, rc):
    """LuCI edits through rpcd's uci object: staged in /tmp/.uci, then
    committed. The plugin sees the commit, not the staging."""
    args = {"config": "system", "section": "system1", "values": {"hostname": "from-luci"}}
    fresh.ssh(f"ubus call uci set '{json.dumps(args)}'")
    assert rc.data(f"data/{SYS}/system=system1")["hostname"] == "OpenWrt"
    fresh.ssh("ubus call uci commit '{\"config\": \"system\"}'")
    assert eventually(
        lambda: rc.data(f"data/{SYS}/system=system1").get("hostname") == "from-luci")


def test_netconf_over_ssh(fresh, netconf_session):
    nc = netconf_session()
    assert "urn:ietf:params:netconf:capability:candidate:1.0" in nc.server_hello
    assert "<hostname>OpenWrt</hostname>" in nc.get_config(
        filter_xml=f'<system xmlns="{SYS_NS}"/>')
    nc.edit_config(hostname_xml("over-netconf"))
    nc.commit()
    assert fresh.ssh("uci get system.system1.hostname") == "over-netconf"


def test_confirmed_commit_rolls_back(fresh, netconf_session):
    nc = netconf_session()
    nc.edit_config(hostname_xml("trial"))
    nc.commit(confirmed_timeout=3)
    assert fresh.ssh("uci get system.system1.hostname") == "trial"
    assert eventually(
        lambda: fresh.ssh("uci get system.system1.hostname") == "OpenWrt", timeout=15)
    assert eventually(lambda: fresh.ssh("cat /proc/sys/kernel/hostname") == "OpenWrt")


def test_invalid_change_is_rejected_and_uci_untouched(fresh, rc):
    before = fresh.ssh("md5sum /etc/config/system")
    r = rc.rejected("PATCH", f"data/{SYS}/system=system1", {SYS: [
        {"section-name": "system1", "log_size": "not-a-number"}]})
    assert r.status == 400, r
    assert fresh.ssh("md5sum /etc/config/system") == before
