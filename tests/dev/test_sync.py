"""UCI <-> NETCONF/RESTCONF synchronisation, against clixon_backend in the
dev container."""

import re
import time

import pytest

from lib.netconf import RpcError, error_message
from dev.conftest import eventually

SYS = "openwrt-system:system"
FW = "openwrt-firewall:firewall"
NET = "openwrt-network:network"


def test_typed_and_generic_read(rc):
    system = rc.data(f"data/{SYS}/system=system1")
    assert system["hostname"] == "OpenWrt"
    ntp = rc.data(f"data/{SYS}/timeserver=ntp")
    assert ntp["server"][0] == "0.openwrt.pool.ntp.org"
    rpcd = rc.data("data/openwrt-uci:uci/package=rpcd")
    types = [s["type"] for s in rpcd["section"]]
    assert types == ["rpcd", "login"]
    # Typed packages are not also in the generic module.
    names = [p["name"] for p in rc.data("data/openwrt-uci:uci")["package"]]
    assert "system" not in names and "network" not in names
    assert "luci" in names


def test_anonymous_sections_named_once(device, rc):
    text = device.file("firewall")
    assert not re.search(r"^config \S+\s*$", text, re.M), text
    assert "config rule 'rule_Allow_Ping'" in text
    assert "renamed" not in device.log()
    # The rules keep their order and content.
    rules = rc.data(f"data/{FW}")["rule"]
    assert rules[0]["section-name"] == "rule_Allow_DHCP_Renew"


def test_patch_writes_uci_and_reloads(device, rc):
    before = device.reloads()
    rc.ok("PATCH", f"data/{SYS}/system=system1", {"openwrt-system:system": [
        {"section-name": "system1", "hostname": "sw1"}]})
    assert device.get("system.system1.hostname") == "sw1"
    assert device.reloads() == before + 1
    # Only what changed was written: other files and spellings untouched.
    assert "option PasswordAuth 'on'" in device.file("dropbear")
    assert "option ttylogin '0'" in device.file("system")


def test_add_reorder_and_delete_section(device, rc):
    rc.ok("POST", f"data/{FW}", {"openwrt-firewall:rule": [
        {"section-name": "ssh", "name": "Allow-SSH", "src": "wan",
         "proto": ["tcp"], "dest_port": "22", "target": "ACCEPT"}]})
    text = device.file("firewall")
    assert "config rule 'ssh'" in text
    assert "list proto 'tcp'" in text
    rules = [r["section-name"] for r in rc.data(f"data/{FW}")["rule"]]
    assert rules[-1] == "ssh"

    rc.ok("DELETE", f"data/{FW}/rule=ssh")
    assert "'ssh'" not in device.file("firewall")


def test_insert_first_keeps_rule_order(device, rc, netconf_session):
    nc = netconf_session()
    nc.edit_config(
        '<firewall xmlns="urn:openwrt:yang:firewall" '
        'xmlns:yang="urn:ietf:params:xml:ns:yang:1">'
        '<rule yang:insert="first"><section-name>first</section-name>'
        "<name>First</name><target>DROP</target></rule></firewall>")
    nc.commit()
    rules = [s for s in device.uci("show", "firewall").splitlines()
             if re.match(r"firewall\.\w+=rule$", s)]
    assert rules[0] == "firewall.first=rule", rules
    # Zones and the other sections keep their places.
    assert device.uci("show", "firewall").splitlines()[0] == "firewall.defaults1=defaults"


def test_list_order(device, rc):
    zone = rc.data(f"data/{FW}/zone=zone_wan")
    zone["network"] = ["wan6", "wan"]
    rc.ok("PUT", f"data/{FW}/zone=zone_wan", {"openwrt-firewall:zone": [zone]})
    assert re.search(r"list network 'wan6'\n\tlist network 'wan'", device.file("firewall"))


def test_invalid_value_rejected(device, rc):
    rc.rejected("PATCH", f"data/{SYS}/system=system1", {"openwrt-system:system": [
        {"section-name": "system1", "log_size": "abc"}]})
    assert device.get("system.system1.log_size") == "128"


def test_one_element_list_stays_an_option(device, rc):
    rc.ok("PATCH", f"data/{NET}/interface=lan", {"openwrt-network:interface": [
        {"section-name": "lan", "ip6assign": 64}]})
    text = device.file("network")
    assert "option ipaddr '192.168.1.1'" in text
    assert "option ip6assign '64'" in text


@pytest.mark.extra_config("extra-unknown")
def test_unknown_options_and_sections_kept(device, rc):
    lan = rc.data(f"data/{NET}/interface=lan")
    extra = {o["name"]: o["value"] for o in lan["extra-option"]}
    # Not modelled, and modelled but invalid (mtu is uint16).
    assert extra == {"foo_bar": "kept", "mtu": "not-a-number"}
    assert "mtu" not in lan
    sections = rc.data(f"data/{NET}")["extra-section"]
    assert sections[0]["name"] == "tp" and sections[0]["type"] == "thirdparty"
    # Editing the section keeps them.
    rc.ok("PATCH", f"data/{NET}/interface=lan", {"openwrt-network:interface": [
        {"section-name": "lan", "ip6assign": 48}]})
    text = device.file("network")
    assert "option foo_bar 'kept'" in text
    assert "option mtu 'not-a-number'" in text
    assert "config thirdparty 'tp'" in text
    # And they can be edited as extra options.
    rc.ok("DELETE", f"data/{NET}/interface=lan/extra-option=foo_bar")
    assert "foo_bar" not in device.file("network")


def test_outside_change_shows_up(device, rc):
    device.uci("set", "system.system1.hostname=outside")
    device.uci("commit", "system")
    assert eventually(lambda: rc.data(f"data/{SYS}/system=system1")["hostname"] == "outside")


def test_outside_anonymous_section_is_named(device, rc):
    device.uci("add", "firewall", "rule")
    device.uci("set", "firewall.@rule[-1].name=From Outside")
    device.uci("set", "firewall.@rule[-1].target=ACCEPT")
    device.uci("commit", "firewall")

    def found():
        rules = rc.data(f"data/{FW}")["rule"]
        return [r for r in rules if r.get("name") == "From Outside"]

    rules = eventually(found)
    assert rules and rules[0]["section-name"] == "rule_From_Outside"
    assert "config rule 'rule_From_Outside'" in device.file("firewall")


def hostname_edit(name):
    return ('<system xmlns="urn:openwrt:yang:system"><system>'
            f"<section-name>system1</section-name><hostname>{name}</hostname>"
            "</system></system>")


def test_conflicting_edit_rejected_until_discarded(device, netconf_session):
    nc = netconf_session()
    nc.edit_config(hostname_edit("mine"))
    # Meanwhile someone else changes the same option.
    device.uci("set", "system.system1.hostname=other")
    device.uci("commit", "system")
    time.sleep(0.5)
    with pytest.raises(RpcError) as e:
        nc.commit()
    assert "changed outside NETCONF" in error_message(str(e.value))
    assert device.get("system.system1.hostname") == "other"

    # Discarding and editing again is fine.
    nc.discard_changes()
    nc.edit_config(hostname_edit("mine"))
    nc.commit()
    assert device.get("system.system1.hostname") == "mine"


def test_outside_change_elsewhere_is_kept(device, netconf_session):
    nc = netconf_session()
    nc.edit_config(
        '<dropbear xmlns="urn:openwrt:yang:dropbear"><dropbear>'
        "<section-name>main</section-name><Port>2222</Port></dropbear></dropbear>")
    nc.edit_config(
        '<system xmlns="urn:openwrt:yang:system"><system>'
        "<section-name>system1</section-name><timezone>CET-1</timezone>"
        "</system></system>")
    # Outside: the hostname, in the same section the candidate edits.
    device.uci("set", "system.system1.hostname=other")
    device.uci("commit", "system")
    time.sleep(0.5)
    nc.commit()
    assert device.get("dropbear.main.Port") == "2222"
    assert device.get("system.system1.timezone") == "CET-1"
    # Not reverted by the candidate's older copy.
    assert device.get("system.system1.hostname") == "other"


def test_confirmed_commit_rolls_back(device, netconf_session):
    nc = netconf_session()
    nc.edit_config(
        '<system xmlns="urn:openwrt:yang:system"><system>'
        "<section-name>system1</section-name><hostname>trial</hostname>"
        "</system></system>")
    nc.commit(confirmed_timeout=2)
    assert device.get("system.system1.hostname") == "trial"
    assert eventually(lambda: device.get("system.system1.hostname") == "OpenWrt", timeout=6)


def test_new_package_rejected(device, rc):
    rc.rejected("POST", "data/openwrt-uci:uci", {"openwrt-uci:package": [
        {"name": "newpkg", "section": [{"name": "a", "type": "b"}]}]})


def test_typed_package_not_in_generic(device, rc):
    rc.rejected("POST", "data/openwrt-uci:uci", {"openwrt-uci:package": [
        {"name": "system", "section": [{"name": "a", "type": "b"}]}]})


def test_generic_package_edit(device, rc):
    rc.ok("PATCH", "data/openwrt-uci:uci/package=luci", {"openwrt-uci:package": [
        {"name": "luci", "section": [{"name": "main", "type": "core",
          "option": [{"name": "lang", "value": "de"}]}]}]})
    assert device.get("luci.main.lang") == "de"
