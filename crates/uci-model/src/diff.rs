//! The UCI operations that turn one package into another.
//!
//! [`diff`] compares the current UCI package with the target a commit wants
//! and lists the libuci calls to make, in order. Only what differs is
//! touched, so options keep their place and spelling (an untouched `option
//! enabled 'yes'` stays that way), and sections keep their order unless the
//! target orders them differently.

use std::collections::{HashMap, HashSet};

use crate::{Ordering, Package, Section, Value, View};

/// One libuci operation on a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// `uci set P.name=stype`: a new named section, appended.
    AddSection { name: String, stype: String },
    /// `uci set P.name=stype` on an existing section: changes its type.
    SetType { name: String, stype: String },
    /// `uci delete P.name`
    DeleteSection { name: String },
    /// `uci set P.section.option=value`
    SetOption {
        section: String,
        option: String,
        value: String,
    },
    /// `uci delete P.section.option`, then `uci add_list` for each value.
    SetList {
        section: String,
        option: String,
        values: Vec<String>,
    },
    /// `uci delete P.section.option`
    DeleteOption { section: String, option: String },
    /// `uci reorder P.section=pos`
    Reorder { section: String, pos: usize },
    /// `uci rename P.section=new_name`
    Rename { section: String, new_name: String },
}

fn set_op(section: &str, option: &str, value: &Value) -> Op {
    match value {
        Value::Option(v) => Op::SetOption {
            section: section.to_string(),
            option: option.to_string(),
            value: v.clone(),
        },
        Value::List(values) => Op::SetList {
            section: section.to_string(),
            option: option.to_string(),
            values: values.clone(),
        },
    }
}

/// The operations that turn `current` into `target.package`.
///
/// For a typed view ([`Ordering::PerType`]) only the order within each
/// section type is the target's; the sections of each type stay in the
/// places that type has in `current`, and new ones are appended.
pub fn diff(current: &Package, target: &View) -> Vec<Op> {
    let lenient = target.lenient();
    let new = &target.package;
    let mut ops = Vec::new();

    let target_names: HashSet<&str> = new.sections.iter().map(|s| s.name.as_str()).collect();
    for s in &current.sections {
        if !target_names.contains(s.name.as_str()) {
            ops.push(Op::DeleteSection {
                name: s.name.clone(),
            });
        }
    }

    for t in &new.sections {
        match current.section(&t.name) {
            Some(c) => {
                if c.stype != t.stype {
                    ops.push(Op::SetType {
                        name: t.name.clone(),
                        stype: t.stype.clone(),
                    });
                }
                diff_options(c, t, lenient, &mut ops);
            }
            None => {
                ops.push(Op::AddSection {
                    name: t.name.clone(),
                    stype: t.stype.clone(),
                });
                for (option, value) in &t.options {
                    ops.push(set_op(&t.name, option, value));
                }
            }
        }
    }

    // The order after the deletes and appends above.
    let mut order: Vec<(String, String)> = current
        .sections
        .iter()
        .filter(|s| target_names.contains(s.name.as_str()))
        .map(|s| (s.name.clone(), new.section(&s.name).unwrap().stype.clone()))
        .collect();
    for t in &new.sections {
        if current.section(&t.name).is_none() {
            order.push((t.name.clone(), t.stype.clone()));
        }
    }

    let desired = desired_order(&order, new, target.ordering);
    let mut sim: Vec<String> = order.into_iter().map(|(name, _)| name).collect();
    for (pos, name) in desired.iter().enumerate() {
        if sim[pos] != *name {
            let from = sim.iter().position(|n| n == name).unwrap();
            let moved = sim.remove(from);
            sim.insert(pos, moved);
            ops.push(Op::Reorder {
                section: name.clone(),
                pos,
            });
        }
    }
    ops
}

fn diff_options(current: &Section, target: &Section, lenient: bool, ops: &mut Vec<Op>) {
    for (option, _) in &current.options {
        if target.get(option).is_none() {
            ops.push(Op::DeleteOption {
                section: current.name.clone(),
                option: option.clone(),
            });
        }
    }
    for (option, value) in &target.options {
        let same = match current.get(option) {
            Some(c) if lenient => c.equivalent(value),
            Some(c) => c == value,
            None => false,
        };
        if !same {
            ops.push(set_op(&target.name, option, value));
        }
    }
}

/// The section order to end with. `order` is the order after deletes and
/// appends, as (name, type).
fn desired_order(order: &[(String, String)], new: &Package, ordering: Ordering) -> Vec<String> {
    match ordering {
        Ordering::Global => new.sections.iter().map(|s| s.name.clone()).collect(),
        Ordering::PerType => {
            // Each type keeps its slots; the target orders the sections in
            // them.
            let mut lists: HashMap<&str, Vec<String>> = HashMap::new();
            for s in &new.sections {
                lists
                    .entry(s.stype.as_str())
                    .or_default()
                    .push(s.name.clone());
            }
            let mut per_type: HashMap<&str, std::vec::IntoIter<String>> = lists
                .into_iter()
                .map(|(t, names)| (t, names.into_iter()))
                .collect();
            order
                .iter()
                .map(|(_, stype)| {
                    per_type
                        .get_mut(stype.as_str())
                        .and_then(Iterator::next)
                        .expect("every slot's type has as many target sections")
                })
                .collect()
        }
    }
}

/// Applies `ops` to `package` the way libuci would. The in-memory
/// [`crate::store::FakeStore`] uses this, and tests check
/// `apply(current, diff(current, target)) == target` with it.
pub fn apply(package: &mut Package, ops: &[Op]) -> crate::Result<()> {
    use crate::Error;
    let pname = package.name.clone();
    let missing = |name: &str| Error(format!("{pname}.{name}: no such section"));
    for op in ops {
        match op {
            Op::AddSection { name, stype } => {
                if package.section(name).is_some() {
                    return Err(Error(format!("{}.{name}: exists", package.name)));
                }
                package.sections.push(Section::new(name, stype));
            }
            Op::SetType { name, stype } => {
                let m = missing(name);
                package.section_mut(name).ok_or(m)?.stype = stype.clone();
            }
            Op::DeleteSection { name } => {
                let before = package.sections.len();
                package.sections.retain(|s| s.name != *name);
                if package.sections.len() == before {
                    return Err(missing(name));
                }
            }
            Op::SetOption {
                section,
                option,
                value,
            } => {
                let m = missing(section);
                let s = package.section_mut(section).ok_or(m)?;
                s.set(option, Value::Option(value.clone()));
            }
            Op::SetList {
                section,
                option,
                values,
            } => {
                let m = missing(section);
                let s = package.section_mut(section).ok_or(m)?;
                // libuci: delete, then add_list appends.
                s.remove(option);
                s.set(option, Value::List(values.clone()));
            }
            Op::DeleteOption { section, option } => {
                let m = missing(section);
                package.section_mut(section).ok_or(m)?.remove(option);
            }
            Op::Reorder { section, pos } => {
                let from = package
                    .sections
                    .iter()
                    .position(|s| s.name == *section)
                    .ok_or_else(|| missing(section))?;
                let s = package.sections.remove(from);
                let pos = (*pos).min(package.sections.len());
                package.sections.insert(pos, s);
            }
            Op::Rename { section, new_name } => {
                if package.section(new_name).is_some() {
                    return Err(Error(format!("{}.{new_name}: exists", package.name)));
                }
                let m = missing(section);
                let s = package.section_mut(section).ok_or(m)?;
                s.name = new_name.clone();
                s.anonymous = false;
            }
        }
    }
    Ok(())
}
