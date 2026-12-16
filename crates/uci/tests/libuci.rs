//! libuci against real files. Needs a libuci, e.g. from
//! scripts/build-host-libuci.sh (see there).

use std::fs;
use std::path::PathBuf;

use uci::Libuci;
use uci_model::diff::{diff, Op};
use uci_model::naming::name_anonymous;
use uci_model::store::UciStore;
use uci_model::{Ordering, Section, Value, View};

struct Dirs {
    root: PathBuf,
}

impl Dirs {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("clixon-uci-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        Dirs { root }
    }
    fn config(&self) -> PathBuf {
        self.root.join("config")
    }
    fn save(&self) -> PathBuf {
        self.root.join("save")
    }
    fn open(&self) -> Libuci {
        Libuci::open(&self.config(), &self.save()).unwrap()
    }
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const FIREWALL: &str = "\
config defaults
\toption input 'REJECT'
\toption syn_flood '1'

config zone 'lan'
\toption name 'lan'
\tlist network 'lan'

config rule
\toption name 'Allow-DHCP-Renew'
\toption src 'wan'

config zone 'wan'
\toption name 'wan'
\toption masq 'yes'

config rule
\toption name 'Allow-Ping'
";

#[test]
fn load_lists_sections_options_and_lists() {
    let d = Dirs::new("load");
    fs::write(d.config().join("firewall"), FIREWALL).unwrap();
    fs::write(d.config().join("not.a-package"), "").unwrap();
    let mut uci = d.open();
    assert_eq!(uci.packages().unwrap(), ["firewall"]);
    let p = uci.load("firewall").unwrap();
    let types: Vec<_> = p.sections.iter().map(|s| s.stype.as_str()).collect();
    assert_eq!(types, ["defaults", "zone", "rule", "zone", "rule"]);
    assert!(p.sections[0].anonymous);
    assert!(!p.sections[1].anonymous);
    assert_eq!(p.sections[1].name, "lan");
    assert_eq!(
        p.sections[1].get("network"),
        Some(&Value::List(vec!["lan".into()]))
    );
    assert_eq!(
        p.sections[3].get("masq"),
        Some(&Value::Option("yes".into()))
    );
    assert!(uci.load("missing").is_err());
}

#[test]
fn naming_then_diff_roundtrip_on_disk() {
    let d = Dirs::new("roundtrip");
    fs::write(d.config().join("firewall"), FIREWALL).unwrap();
    let mut uci = d.open();

    let p = uci.load("firewall").unwrap();
    uci.apply("firewall", &name_anonymous(&p)).unwrap();
    let named = uci.load("firewall").unwrap();
    let names: Vec<_> = named.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["defaults1", "lan", "rule_Allow_DHCP_Renew", "wan", "rule_Allow_Ping"]
    );
    assert!(named.sections.iter().all(|s| !s.anonymous));
    // Options untouched, including their spelling.
    assert_eq!(
        named.section("wan").unwrap().get("masq"),
        Some(&Value::Option("yes".into()))
    );

    // A typed edit: change, add, delete, reorder rules.
    let mut target = named.clone();
    target.section_mut("defaults1").unwrap().remove("syn_flood");
    target
        .section_mut("lan")
        .unwrap()
        .set("network", Value::List(vec!["lan".into(), "guest".into()]));
    target.sections.retain(|s| s.name != "rule_Allow_Ping");
    target.sections.insert(
        2,
        Section::new("ssh", "rule")
            .with("name", "Allow-SSH")
            .with("dest_port", "22"),
    );
    let view = View {
        package: target.clone(),
        ordering: Ordering::PerType,
    };
    let ops = diff(&named, &view);
    uci.apply("firewall", &ops).unwrap();
    let after = uci.load("firewall").unwrap();
    assert!(after.same_as(&target, Ordering::PerType, true), "{after:#?}");
    let rules: Vec<_> = after
        .sections
        .iter()
        .filter(|s| s.stype == "rule")
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(rules, ["ssh", "rule_Allow_DHCP_Renew"]);
    assert_eq!(diff(&after, &view), vec![]);

    let text = fs::read_to_string(d.config().join("firewall")).unwrap();
    assert!(text.contains("list network 'guest'"), "{text}");
    assert!(!text.contains("syn_flood"), "{text}");
    // Nothing left behind in the private delta directory.
    assert!(fs::read_dir(d.save())
        .unwrap()
        .flatten()
        .all(|e| fs::metadata(e.path()).unwrap().len() == 0));
}

#[test]
fn failed_apply_changes_nothing() {
    let d = Dirs::new("atomic");
    fs::write(d.config().join("firewall"), FIREWALL).unwrap();
    let mut uci = d.open();
    let before = fs::read_to_string(d.config().join("firewall")).unwrap();
    let ops = [
        Op::SetOption {
            section: "lan".into(),
            option: "mtu_fix".into(),
            value: "1".into(),
        },
        Op::Rename {
            section: "nope".into(),
            new_name: "x".into(),
        },
    ];
    assert!(uci.apply("firewall", &ops).is_err());
    assert_eq!(
        fs::read_to_string(d.config().join("firewall")).unwrap(),
        before
    );
    // And the dropped change does not come back with the next commit.
    uci.apply(
        "firewall",
        &[Op::SetOption {
            section: "wan".into(),
            option: "mtu_fix".into(),
            value: "1".into(),
        }],
    )
    .unwrap();
    let p = uci.load("firewall").unwrap();
    assert!(p.section("lan").unwrap().get("mtu_fix").is_none());
    assert!(p.section("wan").unwrap().get("mtu_fix").is_some());
}

#[test]
fn staged_changes_of_others_are_neither_seen_nor_committed() {
    // libuci's default delta directory, where "uci set" stages changes.
    let package = format!("cutest{}", std::process::id());
    let d = Dirs::new("staged");
    fs::write(
        d.config().join(&package),
        "config main 'main'\n\toption a '1'\n",
    )
    .unwrap();
    let staged_dir = PathBuf::from("/tmp/.uci");
    if fs::create_dir_all(&staged_dir).is_err() {
        return;
    }
    let staged = staged_dir.join(&package);
    fs::write(&staged, format!("{package}.main.a='2'\n")).unwrap();

    let mut uci = d.open();
    let p = uci.load(&package).unwrap();
    assert_eq!(
        p.section("main").unwrap().get("a"),
        Some(&Value::Option("1".into()))
    );
    uci.apply(
        &package,
        &[Op::SetOption {
            section: "main".into(),
            option: "b".into(),
            value: "x".into(),
        }],
    )
    .unwrap();
    let text = fs::read_to_string(d.config().join(&package)).unwrap();
    let _ = fs::remove_file(&staged);
    assert!(text.contains("option a '1'"), "{text}");
    assert!(text.contains("option b 'x'"), "{text}");
}
