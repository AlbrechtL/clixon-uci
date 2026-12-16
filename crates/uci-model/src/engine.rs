//! Keeping clixon's datastore and UCI in step.
//!
//! [`import`] reads all of UCI into the XML clixon loads into running. It
//! names anonymous sections first, and for typed packages asks the
//! [`Schema`] whether each section fits the module, moving what does not
//! into the catch-all lists, so the import never fails over a value LuCI or
//! a script wrote.
//!
//! [`commit`] writes a datastore tree to UCI, all packages or (as far as
//! UCI allows) none.

use std::collections::{BTreeMap, BTreeSet};

use crate::diff::{diff, Op};
use crate::json::Views;
use crate::naming::name_anonymous;
use crate::store::UciStore;
use crate::xml::{blamed_element, generic_packages, typed_package, Placement};
use crate::{Error, Ordering, Package, Result, Value, View, SECTION_KEY};

/// What the engine needs to know of the YANG modules clixon loaded.
pub trait Schema {
    /// The namespace of `openwrt-<package>` if clixon loaded that module,
    /// i.e. if the package is typed. None for generic packages.
    fn typed_namespace(&self, package: &str) -> Option<String>;

    /// Binds a typed package's XML to its module and validates its values,
    /// without constraints across nodes (must, mandatory, leafref).
    /// Err carries clixon's rpc-error as XML.
    fn check(&mut self, xml: &str) -> std::result::Result<(), String>;
}

/// The result of an [`import`].
#[derive(Debug, Default)]
pub struct Import {
    /// The packages as read (after naming), by name.
    pub packages: BTreeMap<String, Package>,
    /// The XML of all packages: top-level elements, to be wrapped in
    /// `<config>`.
    pub xml: String,
    /// The renames made, per package.
    pub renamed: BTreeMap<String, Vec<Op>>,
    /// Typed packages with something in the catch-all lists.
    pub placements: BTreeMap<String, Placement>,
}

impl Import {
    /// The packages as [`View`]s, as the datastore will show them.
    pub fn views(&self, schema: &dyn Schema) -> Views {
        self.packages
            .iter()
            .map(|(name, p)| {
                let ordering = if schema.typed_namespace(name).is_some() {
                    Ordering::PerType
                } else {
                    Ordering::Global
                };
                (
                    name.clone(),
                    View {
                        package: p.clone(),
                        ordering,
                    },
                )
            })
            .collect()
    }

    /// Human-readable notes on what went into the catch-all lists.
    pub fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        for (package, placement) in &self.placements {
            for s in &placement.extra_sections {
                notes.push(format!("{package}.{s}: not modelled, in extra-section"));
            }
            for (s, o) in &placement.extra_options {
                notes.push(format!("{package}.{s}.{o}: not modelled or invalid, in extra-option"));
            }
        }
        notes.sort();
        notes
    }
}

/// Reads all UCI packages. With `rename`, anonymous sections are named
/// first, in UCI (see [`crate::naming`]).
pub fn import(store: &mut dyn UciStore, schema: &mut dyn Schema, rename: bool) -> Result<Import> {
    let mut packages = BTreeMap::new();
    let mut renamed = BTreeMap::new();
    for name in store.packages()? {
        let mut package = store.load(&name)?;
        if rename {
            let ops = name_anonymous(&package);
            if !ops.is_empty() {
                store.apply(&name, &ops)?;
                package = store.load(&name)?;
                renamed.insert(name.clone(), ops);
            }
        }
        packages.insert(name, package);
    }
    let (xml, placements) = render(&packages, schema);
    Ok(Import {
        packages,
        xml,
        renamed,
        placements,
    })
}

/// The XML of `packages` as clixon loads it, and what of the typed ones
/// went into the catch-all lists.
pub fn render(
    packages: &BTreeMap<String, Package>,
    schema: &mut dyn Schema,
) -> (String, BTreeMap<String, Placement>) {
    let mut xml = String::new();
    let mut placements = BTreeMap::new();
    let mut generic = Vec::new();
    for (name, package) in packages {
        match schema.typed_namespace(name) {
            Some(ns) => {
                let placement = fit(package, &ns, schema);
                xml.push_str(&typed_package(package, &ns, &placement, None));
                if placement != Placement::default() {
                    placements.insert(name.clone(), placement);
                }
            }
            None => generic.push(package),
        }
    }
    if !generic.is_empty() {
        xml.push_str(&generic_packages(generic));
    }
    (xml, placements)
}

/// Decides what of a typed package goes into the catch-all lists: each
/// section is checked on its own; an option clixon blames moves to
/// `extra-option`, a section it cannot place at all to `extra-section`.
pub fn fit(package: &Package, ns: &str, schema: &mut dyn Schema) -> Placement {
    let mut placement = Placement::default();
    for section in &package.sections {
        // Each round moves one option; one more round for the section.
        for _ in 0..=section.options.len() {
            let xml = typed_package(package, ns, &placement, Some(&section.name));
            let Err(error) = schema.check(&xml) else {
                break;
            };
            let blamed = blamed_element(&error);
            let option = blamed.as_deref().filter(|b| {
                *b != SECTION_KEY
                    && section.get(b).is_some()
                    && !placement.is_extra_option(&section.name, b)
            });
            match option {
                Some(o) => {
                    placement
                        .extra_options
                        .insert((section.name.clone(), o.to_string()));
                }
                None => {
                    placement.extra_sections.insert(section.name.clone());
                    break;
                }
            }
        }
    }
    placement
}

/// Checks a target tree before it is committed: every package must be
/// configured where its module says, and exist in UCI.
pub fn validate(store: &mut dyn UciStore, schema: &dyn Schema, target: &Views) -> Result<()> {
    let existing: BTreeSet<String> = store.packages()?.into_iter().collect();
    for (name, view) in target {
        let typed = schema.typed_namespace(name).is_some();
        if typed && view.ordering == Ordering::Global {
            return Err(Error(format!(
                "package {name} has its own module, openwrt-{name}: configure it there, \
                 not in openwrt-uci"
            )));
        }
        if !existing.contains(name) {
            return Err(Error(format!(
                "package {name} does not exist: there is no /etc/config/{name}"
            )));
        }
    }
    Ok(())
}

/// The packages whose configuration differs between `from` and `to`, with
/// the view to write for each: a package missing from `to` is emptied.
fn changed<'a>(from: &'a Views, to: &'a Views) -> Vec<(String, View)> {
    let names: BTreeSet<&String> = from.keys().chain(to.keys()).collect();
    let mut out = Vec::new();
    for name in names {
        let target = match (from.get(name), to.get(name)) {
            (Some(a), Some(b)) => {
                if a.package.same_as(&b.package, b.ordering, b.lenient()) {
                    continue;
                }
                b.clone()
            }
            (Some(a), None) => View {
                package: Package::new(name),
                ordering: a.ordering,
            },
            (None, Some(b)) => b.clone(),
            (None, None) => unreachable!(),
        };
        out.push((name.clone(), target));
    }
    out
}

/// The paths a commit from `from` to `to` changes, as (package, section,
/// option or "" for the section itself), compared with the current UCI
/// content.
pub fn changed_paths(
    store: &mut dyn UciStore,
    from: &Views,
    to: &Views,
) -> Result<BTreeSet<(String, String, String)>> {
    let mut paths = BTreeSet::new();
    for (name, target) in changed(from, to) {
        let current = store.load(&name)?;
        for op in diff(&current, &target) {
            let (section, option) = op_path(&op);
            paths.insert((name.clone(), section.to_string(), option.to_string()));
        }
    }
    Ok(paths)
}

/// The paths UCI changed between two imports, as in [`changed_paths`].
pub fn changed_between(
    old: &BTreeMap<String, Package>,
    new: &BTreeMap<String, Package>,
) -> BTreeSet<(String, String, String)> {
    let mut paths = BTreeSet::new();
    let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for name in names {
        let empty = Package::new(name);
        let a = old.get(name).unwrap_or(&empty);
        let b = new.get(name).unwrap_or(&empty);
        let target = View {
            package: b.clone(),
            ordering: Ordering::Global,
        };
        for op in diff(a, &target) {
            let (section, option) = op_path(&op);
            paths.insert((name.clone(), section.to_string(), option.to_string()));
        }
    }
    paths
}

/// The section and option ("" for the section) an operation touches.
fn op_path(op: &Op) -> (&str, &str) {
    match op {
        Op::AddSection { name, .. }
        | Op::SetType { name, .. }
        | Op::DeleteSection { name } => (name, ""),
        Op::Reorder { section, .. } | Op::Rename { section, .. } => (section, ""),
        Op::SetOption {
            section, option, ..
        }
        | Op::SetList {
            section, option, ..
        }
        | Op::DeleteOption { section, option } => (section, option),
    }
}

/// Writes the configuration `to` to UCI, where it differs from `from`, the
/// configuration UCI had. Returns the packages written. If a package
/// fails, those already written are restored to `from` before the error is
/// returned.
pub fn commit(store: &mut dyn UciStore, from: &Views, to: &Views) -> Result<Vec<String>> {
    let mut written: Vec<String> = Vec::new();
    for (name, target) in changed(from, to) {
        let result = store
            .load(&name)
            .and_then(|current| store.apply(&name, &diff(&current, &target)));
        if let Err(e) = result {
            let mut message = format!("{name}: {e}");
            for done in &written {
                let restore = from.get(done).cloned().unwrap_or_else(|| View {
                    package: Package::new(done),
                    ordering: Ordering::Global,
                });
                let undo = store
                    .load(done)
                    .and_then(|current| store.apply(done, &diff(&current, &restore)));
                if let Err(e) = undo {
                    message.push_str(&format!("; restoring {done} failed too: {e}"));
                }
            }
            return Err(Error(message));
        }
        written.push(name);
    }
    Ok(written)
}

/// A path as in [`changed_paths`]: (package, section, option or "").
pub type Path = (String, String, String);

/// What a path holds.
#[derive(Clone, Debug)]
pub enum Node {
    Absent,
    /// A section, with its type.
    Section(String),
    Value(Value),
}

impl Node {
    fn same(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::Absent, Node::Absent) => true,
            (Node::Section(a), Node::Section(b)) => a == b,
            (Node::Value(a), Node::Value(b)) => a.equivalent(b),
            _ => false,
        }
    }
}

fn node_in(package: Option<&Package>, path: &Path) -> Node {
    let (_, section, option) = path;
    let Some(s) = package.and_then(|p| p.section(section)) else {
        return Node::Absent;
    };
    if option.is_empty() {
        return Node::Section(s.stype.clone());
    }
    match s.get(option) {
        Some(v) => Node::Value(v.clone()),
        None => Node::Absent,
    }
}

/// What `path` holds in `packages`.
pub fn node_at(packages: &BTreeMap<String, Package>, path: &Path) -> Node {
    node_in(packages.get(&path.0), path)
}

/// Paths that both the candidate and someone outside NETCONF changed, since
/// the candidate was last in step with UCI. See [`rebase`].
#[derive(Clone, Debug, Default)]
pub struct Outside {
    pub conflicts: BTreeSet<Path>,
}

impl Outside {
    pub fn clear(&mut self) {
        self.conflicts.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.conflicts.is_empty()
    }
}

/// The conflicting paths where committing `target` would overwrite what
/// was changed outside NETCONF: where the target differs from UCI now
/// (`current`). After discard-changes the candidate is UCI, so there are
/// none.
pub fn overwrites(
    outside: &Outside,
    current: &BTreeMap<String, Package>,
    target: &Views,
) -> Vec<Path> {
    outside
        .conflicts
        .iter()
        .filter(|path| {
            let wanted = node_in(target.get(&path.0).map(|v| &v.package), path);
            !wanted.same(&node_at(current, path))
        })
        .cloned()
        .collect()
}

/// Whether two paths touch the same thing: equal, or one is a whole
/// section the other is in.
fn overlaps(a: &Path, b: &Path) -> bool {
    a.0 == b.0 && a.1 == b.1 && (a.2 == b.2 || a.2.is_empty() || b.2.is_empty())
}

/// Moves a candidate with edits of its own onto a UCI that changed under it:
/// the candidate's edits since `base` (UCI as the candidate last saw it)
/// are replayed onto `new` (UCI now). Returns the candidate's new content,
/// all packages, and the paths both changed.
pub fn rebase(
    base: &BTreeMap<String, Package>,
    candidate: &Views,
    new: &BTreeMap<String, Package>,
) -> (BTreeMap<String, Package>, BTreeSet<Path>) {
    let mut result = new.clone();
    let mut conflicts = BTreeSet::new();
    let outside = changed_between(base, new);
    for (name, view) in candidate {
        let empty = Package::new(name);
        let before = base.get(name).unwrap_or(&empty);
        let edits = diff(before, view);
        if edits.is_empty() {
            continue;
        }
        let mut package = new.get(name).cloned().unwrap_or_else(|| Package::new(name));
        for op in &edits {
            let (section, option) = op_path(op);
            let path = (name.clone(), section.to_string(), option.to_string());
            let clash = outside.iter().any(|o| overlaps(o, &path));
            if clash {
                conflicts.insert(path);
            }
            // A section the outside change deleted cannot take the edit.
            if crate::diff::apply(&mut package, std::slice::from_ref(op)).is_err() {
                conflicts.insert((name.clone(), section.to_string(), String::new()));
            }
        }
        result.insert(name.clone(), package);
    }
    (result, conflicts)
}
