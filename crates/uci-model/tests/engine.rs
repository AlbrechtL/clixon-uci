use std::collections::{BTreeMap, BTreeSet};

use uci_model::engine::{changed_between, changed_paths, commit, fit, import, validate, Schema};
use uci_model::json::{parse, Views};
use uci_model::store::{FakeStore, UciStore};
use uci_model::{Ordering, Package, Section, Value, View};

/// Typed packages with the options each section type has; a value "bad"
/// fails any option's type. check() reads the XML the engine generates.
struct FakeSchema {
    typed: BTreeMap<&'static str, BTreeMap<&'static str, Vec<&'static str>>>,
    checks: usize,
}

impl FakeSchema {
    fn new() -> Self {
        let mut typed = BTreeMap::new();
        typed.insert(
            "network",
            BTreeMap::from([
                ("interface", vec!["proto", "ipaddr", "netmask", "device", "dns"]),
                ("device", vec!["name", "type", "ports"]),
            ]),
        );
        FakeSchema { typed, checks: 0 }
    }
}

/// (element, text) of the children of the element at `depth`, in a flat
/// reading of the generated XML.
fn elements(xml: &str) -> Vec<(usize, String, String)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        let text_before = &rest[..start];
        if let Some(last) = out.last_mut() {
            let (d, _, t): &mut (usize, String, String) = last;
            if *d == depth && t.is_empty() {
                *t = text_before.to_string();
            }
        }
        rest = &rest[start + 1..];
        let end = rest.find('>').unwrap();
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        if let Some(_close) = tag.strip_prefix('/') {
            depth -= 1;
        } else {
            depth += 1;
            let name = tag.split_whitespace().next().unwrap().to_string();
            out.push((depth, name, String::new()));
        }
    }
    out
}

impl Schema for FakeSchema {
    fn typed_namespace(&self, package: &str) -> Option<String> {
        self.typed
            .contains_key(package)
            .then(|| format!("urn:openwrt:yang:{package}"))
    }

    fn check(&mut self, xml: &str) -> Result<(), String> {
        self.checks += 1;
        let els = elements(xml);
        let package = &els[0].1;
        let types = &self.typed[package.as_str()];
        let mut options: Option<&Vec<&str>> = None;
        let mut in_extra = false;
        for (depth, name, text) in &els[1..] {
            match depth {
                2 => {
                    in_extra = name == "extra-section";
                    if in_extra {
                        continue;
                    }
                    options = types.get(name.as_str());
                    if options.is_none() {
                        return Err(format!("<rpc-error><bad-element>{name}</bad-element></rpc-error>"));
                    }
                }
                3 if !in_extra => {
                    if name == "section-name" || name.starts_with("extra-") {
                        continue;
                    }
                    if !options.unwrap().contains(&name.as_str()) {
                        return Err(format!("<rpc-error><bad-element>{name}</bad-element></rpc-error>"));
                    }
                    if text == "bad" {
                        return Err(format!(
                            "<rpc-error><error-path>/nw:{package}/nw:x[nw:section-name='y']/nw:{name}</error-path></rpc-error>"
                        ));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn network() -> Package {
    Package::new("network")
        .with(
            Section::new("loopback", "interface")
                .with("device", "lo")
                .with("proto", "static")
                .with("ipaddr", "127.0.0.1"),
        )
        .with(
            Section::new("brlan", "device")
                .with("name", "br-lan")
                .with("type", "bridge")
                .with_list("ports", &["lan1", "lan2"]),
        )
        .with(
            Section::new("lan", "interface")
                .with("device", "br-lan")
                .with("proto", "static")
                .with("ip6assign", "60")
                .with("netmask", "bad"),
        )
        .with(Section::new("x", "switch_vlan").with("vlan", "1"))
}

fn system() -> Package {
    let mut s = Section::new("cfg01e48a", "system").with("hostname", "OpenWrt");
    s.anonymous = true;
    Package::new("system").with(s)
}

#[test]
fn import_names_and_places() {
    let mut store = FakeStore::new([network(), system()]);
    let mut schema = FakeSchema::new();
    let imp = import(&mut store, &mut schema, true).unwrap();

    // Anonymous sections named in UCI.
    assert_eq!(store.load("system").unwrap().sections[0].name, "system1");
    assert!(imp.renamed.contains_key("system"));
    assert!(!imp.renamed.contains_key("network"));

    // Unknown option, invalid value and unknown section type: kept.
    let p = &imp.placements["network"];
    assert!(p.is_extra_option("lan", "ip6assign"));
    assert!(p.is_extra_option("lan", "netmask"));
    assert!(!p.is_extra_option("lan", "proto"));
    assert!(p.is_extra_section("x"));
    assert_eq!(imp.notes().len(), 3);

    assert!(imp.xml.starts_with("<network xmlns=\"urn:openwrt:yang:network\">"));
    assert!(imp.xml.contains("<extra-option><name>netmask</name><value>bad</value></extra-option>"));
    assert!(imp.xml.contains("<extra-section><name>x</name><type>switch_vlan</type>"));
    assert!(imp.xml.contains(
        "<uci xmlns=\"urn:openwrt:yang:uci\"><package><name>system</name>\
         <section><name>system1</name><type>system</type>"
    ));
    // Clean sections are checked once.
    assert!(schema.checks <= 8, "{}", schema.checks);

    // A second import changes nothing.
    let again = import(&mut store, &mut schema, true).unwrap();
    assert!(again.renamed.is_empty());
    assert_eq!(again.xml, imp.xml);
}

#[test]
fn fit_of_a_clean_package_is_empty() {
    let mut schema = FakeSchema::new();
    let p = Package::new("network").with(Section::new("wan", "interface").with("proto", "dhcp"));
    assert_eq!(fit(&p, "ns", &mut schema), Default::default());
}

fn views_of(store: &mut FakeStore, schema: &mut FakeSchema) -> Views {
    let imp = import(store, schema, true).unwrap();
    imp.views(schema)
}

#[test]
fn commit_writes_only_changed_packages() {
    let mut store = FakeStore::new([network(), system()]);
    let mut schema = FakeSchema::new();
    let from = views_of(&mut store, &mut schema);
    let commits_before = store.commits.clone();

    let mut to = from.clone();
    to.get_mut("system")
        .unwrap()
        .package
        .sections[0]
        .set("hostname", Value::Option("sw1".into()));
    let written = commit(&mut store, &from, &to).unwrap();
    assert_eq!(written, ["system"]);
    assert_eq!(
        store.load("system").unwrap().sections[0].get("hostname"),
        Some(&Value::Option("sw1".into()))
    );
    assert_eq!(store.commits.get("network"), commits_before.get("network"));

    // Revert = commit back.
    assert_eq!(commit(&mut store, &to, &from).unwrap(), ["system"]);
    assert_eq!(
        store.load("system").unwrap().sections[0].get("hostname"),
        Some(&Value::Option("OpenWrt".into()))
    );
}

/// Fails apply() for one package.
struct Failing {
    inner: FakeStore,
    fail: &'static str,
}

impl UciStore for Failing {
    fn packages(&mut self) -> uci_model::Result<Vec<String>> {
        self.inner.packages()
    }
    fn load(&mut self, p: &str) -> uci_model::Result<Package> {
        self.inner.load(p)
    }
    fn apply(&mut self, p: &str, ops: &[uci_model::diff::Op]) -> uci_model::Result<()> {
        if p == self.fail {
            return Err(uci_model::Error::msg("disk full"));
        }
        self.inner.apply(p, ops)
    }
}

#[test]
fn failed_commit_restores_what_it_wrote() {
    let mut fake = FakeStore::new([network(), system()]);
    let mut schema = FakeSchema::new();
    let from = views_of(&mut fake, &mut schema);
    let mut to = from.clone();
    for v in to.values_mut() {
        v.package.sections[0].set("touched", Value::Option("1".into()));
    }
    let mut store = Failing {
        inner: fake,
        fail: "system",
    };
    let err = commit(&mut store, &from, &to).unwrap_err();
    assert!(err.0.contains("disk full"), "{err}");
    // network was written first, then restored.
    let n = store.inner.load("network").unwrap();
    assert!(n.sections[0].get("touched").is_none());
}

#[test]
fn validate_checks_placement_and_existence() {
    let mut store = FakeStore::new([network(), system()]);
    let schema = FakeSchema::new();
    let generic_network = parse(
        r#"{"openwrt-uci:uci": {"package": [{"name": "network", "section": []}]}}"#,
    )
    .unwrap();
    assert!(validate(&mut store, &schema, &generic_network).is_err());
    let new_package = parse(
        r#"{"openwrt-uci:uci": {"package": [{"name": "newpkg", "section": []}]}}"#,
    )
    .unwrap();
    assert!(validate(&mut store, &schema, &new_package).is_err());
    let ok = parse(r#"{"openwrt-uci:uci": {"package": [{"name": "system"}]}}"#).unwrap();
    assert!(validate(&mut store, &schema, &ok).is_ok());
}

#[test]
fn conflict_paths() {
    let mut store = FakeStore::new([network(), system()]);
    let mut schema = FakeSchema::new();
    let before = import(&mut store, &mut schema, true).unwrap();
    // Someone else changes the hostname.
    let mut sys = store.load("system").unwrap();
    sys.sections[0].set("hostname", Value::Option("other".into()));
    store.packages.insert("system".into(), sys);
    let after = import(&mut store, &mut schema, true).unwrap();
    let oob = changed_between(&before.packages, &after.packages);
    assert_eq!(
        oob,
        BTreeSet::from([("system".into(), "system1".into(), "hostname".into())])
    );

    // A commit based on the old tree that sets the hostname collides...
    let from = before.views(&schema);
    let mut to = from.clone();
    to.get_mut("system").unwrap().package.sections[0]
        .set("hostname", Value::Option("mine".into()));
    let paths = changed_paths(&mut store, &after.views(&schema), &to).unwrap();
    assert!(!paths.is_disjoint(&oob));

    // ...one that leaves it alone does not.
    let mut to2 = after.views(&schema);
    to2.get_mut("network").unwrap().package.sections[0]
        .set("proto", Value::Option("dhcp".into()));
    let paths2 = changed_paths(&mut store, &after.views(&schema), &to2).unwrap();
    assert!(paths2.is_disjoint(&oob));
    assert_eq!(to2["network"].ordering, Ordering::PerType);
    let _: View = to2["system"].clone();
}

#[test]
fn rebase_keeps_both_sides_and_finds_conflicts() {
    use uci_model::engine::{overwrites, rebase, Outside};
    let mut store = FakeStore::new([network(), system()]);
    let mut schema = FakeSchema::new();
    let base = import(&mut store, &mut schema, true).unwrap();
    // The client edits the candidate: network and the hostname.
    let mut candidate = base.views(&schema);
    candidate.get_mut("network").unwrap().package.sections[0]
        .set("proto", Value::Option("dhcp".into()));
    candidate.get_mut("system").unwrap().package.sections[0]
        .set("hostname", Value::Option("mine".into()));
    // Someone else changes the hostname and the time zone.
    let mut sys = store.load("system").unwrap();
    sys.sections[0].set("hostname", Value::Option("other".into()));
    sys.sections[0].set("timezone", Value::Option("CET".into()));
    store.packages.insert("system".into(), sys);
    let new = import(&mut store, &mut schema, true).unwrap();

    let (rebased, conflicts) = rebase(&base.packages, &candidate, &new.packages);
    // Both edits survive: the client's proto and hostname, the outside
    // time zone.
    let s = &rebased["system"].sections[0];
    assert_eq!(s.get("hostname"), Some(&Value::Option("mine".into())));
    assert_eq!(s.get("timezone"), Some(&Value::Option("CET".into())));
    assert_eq!(
        rebased["network"].sections[0].get("proto"),
        Some(&Value::Option("dhcp".into()))
    );
    let hostname = ("system".to_string(), "system1".to_string(), "hostname".to_string());
    assert_eq!(conflicts, BTreeSet::from([hostname.clone()]));

    // Committing the rebased candidate would overwrite "other".
    let outside = Outside { conflicts };
    let views = |packages: &BTreeMap<String, Package>| -> Views {
        packages
            .iter()
            .map(|(n, p)| (n.clone(), View { package: p.clone(), ordering: Ordering::PerType }))
            .collect()
    };
    assert_eq!(overwrites(&outside, &new.packages, &views(&rebased)), [hostname]);
    // After discard-changes (candidate = UCI) nothing is overwritten.
    assert!(overwrites(&outside, &new.packages, &views(&new.packages)).is_empty());
}

#[test]
fn rebase_without_conflict() {
    use uci_model::engine::rebase;
    let mut store = FakeStore::new([network(), system()]);
    let mut schema = FakeSchema::new();
    let base = import(&mut store, &mut schema, true).unwrap();
    let mut candidate = base.views(&schema);
    candidate.get_mut("network").unwrap().package.sections[0]
        .set("proto", Value::Option("dhcp".into()));
    let mut sys = store.load("system").unwrap();
    sys.sections[0].set("hostname", Value::Option("other".into()));
    store.packages.insert("system".into(), sys);
    let new = import(&mut store, &mut schema, true).unwrap();
    let (rebased, conflicts) = rebase(&base.packages, &candidate, &new.packages);
    assert!(conflicts.is_empty());
    assert_eq!(
        rebased["system"].sections[0].get("hostname"),
        Some(&Value::Option("other".into()))
    );
}
