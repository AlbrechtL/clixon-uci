//! Stable names for anonymous sections.
//!
//! libuci names an anonymous section `cfgNNHHHH` after its position and a
//! hash of its content, so the name changes whenever the section does. A
//! NETCONF list key must not, so the importer renames anonymous sections
//! once, to names that stay: the type and the section's `name` option if it
//! has a usable one (`rule_Allow_DHCP_Renew`), else the type and a number
//! (`rule3`). Code that addresses sections as `@rule[0]` keeps working.

use std::collections::HashSet;

use crate::diff::Op;
use crate::{Package, Value};

/// Longest name derived from a `name` option, before the type prefix.
const MAX_FROM_OPTION: usize = 40;

/// Replaces every character that UCI does not allow in names with `_`,
/// collapsing runs of them and trimming them at the ends.
pub fn sanitize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            if pending && !out.is_empty() {
                out.push('_');
            }
            pending = false;
            out.push(c);
        } else {
            pending = true;
        }
    }
    out
}

/// The renames that give the anonymous sections of `package` stable names.
pub fn name_anonymous(package: &Package) -> Vec<Op> {
    let mut taken: HashSet<String> = package
        .sections
        .iter()
        .filter(|s| !s.anonymous)
        .map(|s| s.name.clone())
        .collect();
    // An automatic name may become someone's new name; never reuse one
    // while its section still has it.
    taken.extend(
        package
            .sections
            .iter()
            .filter(|s| s.anonymous)
            .map(|s| s.name.clone()),
    );

    let mut ops = Vec::new();
    for s in package.sections.iter().filter(|s| s.anonymous) {
        let mut stype = sanitize(&s.stype);
        if stype.is_empty() {
            stype = "section".to_string();
        }
        let from_option = match s.get("name") {
            Some(Value::Option(n)) => {
                let mut n = sanitize(n);
                n.truncate(MAX_FROM_OPTION);
                let n = n.trim_end_matches('_').to_string();
                (!n.is_empty()).then(|| format!("{stype}_{n}"))
            }
            _ => None,
        };
        let new_name = match from_option {
            Some(n) if !taken.contains(&n) => n,
            _ => (1..)
                .map(|i| format!("{stype}{i}"))
                .find(|n| !taken.contains(n))
                .expect("some number is free"),
        };
        taken.insert(new_name.clone());
        ops.push(Op::Rename {
            section: s.name.clone(),
            new_name,
        });
    }
    ops
}
