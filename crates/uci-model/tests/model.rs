use uci_model::diff::{apply, diff, Op};
use uci_model::json::parse;
use uci_model::naming::{name_anonymous, sanitize};
use uci_model::store::{FakeStore, UciStore};
use uci_model::xml::{blamed_element, generic_packages, typed_package, Placement};
use uci_model::{Ordering, Package, Section, Value, View};

fn firewall() -> Package {
    Package::new("firewall")
        .with(
            Section::new("defaults", "defaults")
                .with("input", "REJECT")
                .with("syn_flood", "1"),
        )
        .with(
            Section::new("lan", "zone")
                .with("name", "lan")
                .with_list("network", &["lan"]),
        )
        .with(Section::new("r1", "rule").with("name", "Allow-DHCP"))
        .with(
            Section::new("wan", "zone")
                .with("name", "wan")
                .with("masq", "1"),
        )
        .with(Section::new("r2", "rule").with("name", "Allow-Ping"))
}

fn roundtrip(current: &Package, target: View) {
    let ops = diff(current, &target);
    let mut p = current.clone();
    apply(&mut p, &ops).unwrap();
    assert!(
        p.same_as(&target.package, target.ordering, target.lenient()),
        "after {ops:?}:\n{p:#?}\nwanted\n{:#?}",
        target.package
    );
    // Nothing left to do.
    assert_eq!(diff(&p, &target), vec![]);
}

#[test]
fn unchanged_is_no_op() {
    let p = firewall();
    for ordering in [Ordering::Global, Ordering::PerType] {
        let view = View {
            package: p.clone(),
            ordering,
        };
        assert_eq!(diff(&p, &view), vec![]);
    }
}

#[test]
fn option_changes_touch_only_what_differs() {
    let current = firewall();
    let mut target = current.clone();
    target.section_mut("defaults").unwrap().remove("syn_flood");
    target
        .section_mut("wan")
        .unwrap()
        .set("mtu_fix", Value::Option("1".into()));
    target
        .section_mut("lan")
        .unwrap()
        .set("network", Value::List(vec!["lan".into(), "guest".into()]));
    let view = View {
        package: target,
        ordering: Ordering::PerType,
    };
    assert_eq!(
        diff(&current, &view),
        vec![
            Op::DeleteOption {
                section: "defaults".into(),
                option: "syn_flood".into()
            },
            Op::SetList {
                section: "lan".into(),
                option: "network".into(),
                values: vec!["lan".into(), "guest".into()]
            },
            Op::SetOption {
                section: "wan".into(),
                option: "mtu_fix".into(),
                value: "1".into()
            },
        ]
    );
    roundtrip(&current, view);
}

#[test]
fn typed_view_keeps_options_that_are_one_element_lists() {
    // UCI: option ipaddr; typed leaf-list: ["..."]. Not a change.
    let current = Package::new("network")
        .with(Section::new("lan", "interface").with("ipaddr", "192.168.1.1/24"));
    let target = Package::new("network").with(
        Section::new("lan", "interface").with_list("ipaddr", &["192.168.1.1/24"]),
    );
    let typed = View {
        package: target.clone(),
        ordering: Ordering::PerType,
    };
    assert_eq!(diff(&current, &typed), vec![]);
    // The generic view shows options and lists as they are.
    let generic = View {
        package: target,
        ordering: Ordering::Global,
    };
    assert_eq!(diff(&current, &generic).len(), 1);
}

#[test]
fn add_delete_and_type_change() {
    let current = firewall();
    let mut target = current.clone();
    target.sections.retain(|s| s.name != "r1");
    target
        .sections
        .push(Section::new("guest", "zone").with("name", "guest"));
    target.section_mut("r2").unwrap().stype = "redirect".into();
    for ordering in [Ordering::Global, Ordering::PerType] {
        roundtrip(
            &current,
            View {
                package: target.clone(),
                ordering,
            },
        );
    }
}

#[test]
fn per_type_reorder_keeps_the_type_slots() {
    let current = firewall();
    // The typed view lists types one after another, and swaps the rules.
    let target = Package::new("firewall")
        .with(current.section("defaults").unwrap().clone())
        .with(current.section("lan").unwrap().clone())
        .with(current.section("wan").unwrap().clone())
        .with(current.section("r2").unwrap().clone())
        .with(current.section("r1").unwrap().clone());
    let view = View {
        package: target,
        ordering: Ordering::PerType,
    };
    let mut p = current.clone();
    apply(&mut p, &diff(&current, &view)).unwrap();
    let names: Vec<_> = p.sections.iter().map(|s| s.name.as_str()).collect();
    // Zones and rules stay interleaved as before; only the rules swapped.
    assert_eq!(names, ["defaults", "lan", "r2", "wan", "r1"]);
}

#[test]
fn global_reorder_and_insert_first() {
    let current = firewall();
    let mut target = current.clone();
    target.sections.reverse();
    target
        .sections
        .insert(0, Section::new("first", "include").with("path", "/etc/x"));
    roundtrip(
        &current,
        View {
            package: target,
            ordering: Ordering::Global,
        },
    );
}

#[test]
fn per_type_insert_first_of_type() {
    let current = firewall();
    let mut target = current.clone();
    let pos = target.sections.iter().position(|s| s.name == "r1").unwrap();
    target
        .sections
        .insert(pos, Section::new("r0", "rule").with("name", "New"));
    let view = View {
        package: target,
        ordering: Ordering::PerType,
    };
    let mut p = current.clone();
    apply(&mut p, &diff(&current, &view)).unwrap();
    let rules: Vec<_> = p
        .sections
        .iter()
        .filter(|s| s.stype == "rule")
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(rules, ["r0", "r1", "r2"]);
    roundtrip(&current, view);
}

#[test]
fn naming() {
    assert_eq!(sanitize("Allow-DHCP-Renew"), "Allow_DHCP_Renew");
    assert_eq!(sanitize("  a..b  "), "a_b");
    assert_eq!(sanitize("---"), "");

    let anon = |name: &str, stype: &str| {
        let mut s = Section::new(name, stype);
        s.anonymous = true;
        s
    };
    let package = Package::new("firewall")
        .with(anon("cfg01e63d", "defaults"))
        .with(anon("cfg02dc81", "zone").with("name", "lan"))
        .with(anon("cfg03dc81", "zone").with("name", "lan"))
        .with(anon("cfg0492bd", "rule").with("name", "Allow-DHCP-Renew"))
        .with(Section::new("rule1", "rule"))
        .with(anon("cfg05", "rule"))
        .with(anon("cfg06", "wifi-iface"));
    let renames: Vec<_> = name_anonymous(&package)
        .into_iter()
        .map(|op| match op {
            Op::Rename { section, new_name } => (section, new_name),
            op => panic!("{op:?}"),
        })
        .collect();
    let new: Vec<_> = renames.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(
        new,
        [
            "defaults1",
            "zone_lan",
            "zone1",
            "rule_Allow_DHCP_Renew",
            "rule2",
            "wifi_iface1"
        ]
    );
    let mut p = package.clone();
    apply(&mut p, &name_anonymous(&package)).unwrap();
    assert!(p.sections.iter().all(|s| !s.anonymous));
}

#[test]
fn json_typed_and_generic() {
    let json = r#"{
      "openwrt-network:network": {
        "interface": [
          {"section-name": "lan", "proto": "static", "ipaddr": ["192.168.1.1/24"],
           "mtu": 1500, "extra-option": [{"name": "foo", "value": "bar"}],
           "extra-list": [{"name": "l", "value": ["a", "b"]}]}
        ],
        "device": [{"section-name": "brlan", "name": "br-lan", "type": "bridge",
                    "ports": ["lan1", "lan2"]}],
        "bridge-vlan": [{"section-name": "v1", "device": "br-lan", "vlan": 1}],
        "state": {"up": true},
        "extra-section": [{"name": "x", "type": "custom",
                           "option": [{"name": "o", "value": "v"}]}]
      },
      "openwrt-uci:uci": {"package": [
        {"name": "luci", "section": [
          {"name": "main", "type": "core", "option": [{"name": "lang", "value": "auto"}],
           "list": [{"name": "mediaurlbase", "value": ["/a"]}]}]}
      ]},
      "ietf-netconf-acm:nacm": {"enable-nacm": true}
    }"#;
    let views = parse(json).unwrap();
    assert_eq!(views.len(), 2);
    let network = &views["network"];
    assert_eq!(network.ordering, Ordering::PerType);
    let lan = network.package.section("lan").unwrap();
    assert_eq!(lan.stype, "interface");
    assert_eq!(lan.get("mtu"), Some(&Value::Option("1500".into())));
    assert_eq!(lan.get("foo"), Some(&Value::Option("bar".into())));
    assert_eq!(
        lan.get("l"),
        Some(&Value::List(vec!["a".into(), "b".into()]))
    );
    assert_eq!(network.package.section("x").unwrap().stype, "custom");
    assert_eq!(network.package.section("v1").unwrap().stype, "bridge-vlan");
    assert_eq!(network.package.sections.len(), 4);
    let luci = &views["luci"];
    assert_eq!(luci.ordering, Ordering::Global);
    assert_eq!(
        luci.package.section("main").unwrap().get("mediaurlbase"),
        Some(&Value::List(vec!["/a".into()]))
    );
}

#[test]
fn json_rejects_duplicates_and_bad_names() {
    let dup = r#"{"openwrt-network:network": {
        "interface": [{"section-name": "lan"}],
        "device": [{"section-name": "lan"}]}}"#;
    assert!(parse(dup).is_err());
    let twice = r#"{"openwrt-network:network": {},
        "openwrt-uci:uci": {"package": [{"name": "network"}]}}"#;
    assert!(parse(twice).is_err());
    let bad = r#"{"openwrt-uci:uci": {"package": [{"name": "x",
        "section": [{"name": "a-b", "type": "t"}]}]}}"#;
    assert!(parse(bad).is_err());
    let dup_opt = r#"{"openwrt-system:system": {"system": [{"section-name": "s",
        "hostname": "a", "extra-option": [{"name": "hostname", "value": "b"}]}]}}"#;
    assert!(parse(dup_opt).is_err());
    assert!(parse("").unwrap().is_empty());
}

#[test]
fn xml_typed_with_placement() {
    let p = Package::new("network")
        .with(
            Section::new("lan", "interface")
                .with("proto", "static")
                .with("odd", "x<y")
                .with_list("dns", &["1.1.1.1", "8.8.8.8"]),
        )
        .with(Section::new("c", "custom").with("o", "v"));
    let mut placement = Placement::default();
    placement
        .extra_options
        .insert(("lan".into(), "odd".into()));
    placement.extra_sections.insert("c".into());
    assert_eq!(
        typed_package(&p, "urn:openwrt:yang:network", &placement, None),
        "<network xmlns=\"urn:openwrt:yang:network\">\
         <interface><section-name>lan</section-name><proto>static</proto>\
         <extra-option><name>odd</name><value>x&lt;y</value></extra-option>\
         <dns>1.1.1.1</dns><dns>8.8.8.8</dns></interface>\
         <extra-section><name>c</name><type>custom</type>\
         <option><name>o</name><value>v</value></option></extra-section>\
         </network>"
    );
    assert_eq!(
        generic_packages([&Package::new("x").with(Section::new("s", "t").with_list("l", &[]))]),
        "<uci xmlns=\"urn:openwrt:yang:uci\"><package><name>x</name>\
         <section><name>s</name><type>t</type><list><name>l</name></list></section>\
         </package></uci>"
    );
}

#[test]
fn import_export_roundtrip_through_json() {
    // What the importer writes as XML, clixon returns as JSON; reading that
    // back must give the same package. JSON written by hand here, in the
    // shape clixon prints.
    let p = Package::new("dropbear").with(
        Section::new("main", "dropbear")
            .with("PasswordAuth", "on")
            .with("Port", "22"),
    );
    let json = r#"{"openwrt-dropbear:dropbear": {"dropbear": [
        {"section-name": "main", "PasswordAuth": "on", "Port": 22}]}}"#;
    let views = parse(json).unwrap();
    let view = &views["dropbear"];
    assert!(view.package.same_as(&p, view.ordering, true));
    assert_eq!(diff(&p, view), vec![]);
}

#[test]
fn blamed_elements() {
    let unknown = r#"<rpc-reply><rpc-error><error-type>application</error-type>
        <error-tag>unknown-element</error-tag><error-info>
        <bad-element>foo</bad-element></error-info></rpc-error></rpc-reply>"#;
    assert_eq!(blamed_element(unknown).as_deref(), Some("foo"));
    let path = r#"<rpc-error><error-tag>invalid-value</error-tag>
        <error-path>/nw:network/nw:interface[nw:section-name='lan']/nw:mtu</error-path>
        </rpc-error>"#;
    assert_eq!(blamed_element(path).as_deref(), Some("mtu"));
    assert_eq!(blamed_element("<rpc-error/>"), None);
}

#[test]
fn fake_store_applies_and_counts() {
    let mut store = FakeStore::new([firewall()]);
    assert_eq!(store.packages().unwrap(), ["firewall"]);
    store
        .apply(
            "firewall",
            &[Op::DeleteSection {
                name: "r1".into(),
            }],
        )
        .unwrap();
    assert!(store.load("firewall").unwrap().section("r1").is_none());
    assert_eq!(store.commits["firewall"], 1);
    assert!(store
        .apply(
            "firewall",
            &[Op::DeleteSection {
                name: "nope".into()
            }]
        )
        .is_err());
}
