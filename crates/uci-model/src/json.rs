//! Reads the RFC 7951 JSON of a clixon datastore tree into UCI packages.
//!
//! The JSON is what clixon prints for a transaction's source or target (see
//! the crate documentation for the shape). Members of other modules are
//! ignored. Values need no YANG: a JSON array is a UCI list, anything else
//! an option; numbers print as they are and booleans as `1`/`0`.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Map, Value as Json};

use crate::{
    valid_name, valid_package_name, valid_type, Error, Ordering, Package, Result, Section, Value,
    View, EXTRA_LIST, EXTRA_OPTION, EXTRA_SECTION, SECTION_KEY, TYPED_MODULE_PREFIX, UCI_MODULE,
};

/// The packages in a datastore tree, by name.
pub type Views = BTreeMap<String, View>;

/// Parses a datastore tree. An empty string is an empty tree.
pub fn parse(json: &str) -> Result<Views> {
    let mut views = Views::new();
    if json.trim().is_empty() {
        return Ok(views);
    }
    let root: Json =
        serde_json::from_str(json).map_err(|e| Error(format!("datastore JSON: {e}")))?;
    let root = root
        .as_object()
        .ok_or_else(|| Error::msg("datastore JSON is not an object"))?;

    for (key, value) in root {
        let Some((module, node)) = key.split_once(':') else {
            continue;
        };
        if module == UCI_MODULE && node == "uci" {
            for package in array(value.get("package"), "/uci/package")? {
                let view = generic_package(package)?;
                insert(&mut views, view)?;
            }
        } else if module.strip_prefix(TYPED_MODULE_PREFIX) == Some(node) {
            let view = typed_package(node, value)?;
            insert(&mut views, view)?;
        }
    }
    Ok(views)
}

fn insert(views: &mut Views, view: View) -> Result<()> {
    let name = view.package.name.clone();
    if views.insert(name.clone(), view).is_some() {
        return Err(Error(format!(
            "package {name} is configured twice: in its own module and in {UCI_MODULE}"
        )));
    }
    Ok(())
}

fn array<'a>(v: Option<&'a Json>, path: &str) -> Result<&'a [Json]> {
    match v {
        None | Some(Json::Null) => Ok(&[]),
        Some(Json::Array(a)) => Ok(a),
        Some(_) => Err(Error(format!("{path}: not a list"))),
    }
}

fn object<'a>(v: &'a Json, path: &str) -> Result<&'a Map<String, Json>> {
    v.as_object()
        .ok_or_else(|| Error(format!("{path}: not an object")))
}

fn string(v: Option<&Json>, path: &str) -> Result<String> {
    match v {
        Some(v) => scalar(v, path),
        None => Err(Error(format!("{path}: missing"))),
    }
}

/// A leaf value as UCI text.
fn scalar(v: &Json, path: &str) -> Result<String> {
    match v {
        Json::String(s) => Ok(s.clone()),
        Json::Number(n) => Ok(n.to_string()),
        Json::Bool(b) => Ok(if *b { "1" } else { "0" }.to_string()),
        // [null] is a leaf of type empty: present means "1".
        Json::Array(a) if a.len() == 1 && a[0].is_null() => Ok("1".to_string()),
        _ => Err(Error(format!("{path}: not a leaf value"))),
    }
}

fn check_name(name: &str, what: &str, path: &str) -> Result<()> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(Error(format!(
            "{path}: invalid {what} name '{name}': only letters, digits and _"
        )))
    }
}

fn generic_package(v: &Json) -> Result<View> {
    let o = object(v, "/uci/package")?;
    let name = string(o.get("name"), "/uci/package/name")?;
    if !valid_package_name(&name) {
        return Err(Error(format!("/uci/package: invalid package name '{name}'")));
    }
    let path = format!("/uci/package[name='{name}']");
    let mut package = Package::new(&name);
    let mut seen = HashSet::new();
    for s in array(o.get("section"), &path)? {
        let section = generic_section(s, &path)?;
        if !seen.insert(section.name.clone()) {
            return Err(Error(format!("{path}: section {} twice", section.name)));
        }
        package.sections.push(section);
    }
    Ok(View {
        package,
        ordering: Ordering::Global,
    })
}

/// A section of the generic module, also an `extra-section` of a typed one.
fn generic_section(v: &Json, path: &str) -> Result<Section> {
    let o = object(v, path)?;
    let name = string(o.get("name"), &format!("{path}/section/name"))?;
    check_name(&name, "section", path)?;
    let path = format!("{path}/section[name='{name}']");
    let stype = string(o.get("type"), &format!("{path}/type"))?;
    if !valid_type(&stype) {
        return Err(Error(format!("{path}: invalid section type '{stype}'")));
    }
    let mut section = Section::new(&name, &stype);
    extra_options(o, "option", "list", &mut section, &path)?;
    Ok(section)
}

/// Adds the `option[name]/value` and `list[name]/value` entries.
fn extra_options(
    o: &Map<String, Json>,
    options: &str,
    lists: &str,
    section: &mut Section,
    path: &str,
) -> Result<()> {
    for e in array(o.get(options), path)? {
        let e = object(e, path)?;
        let name = string(e.get("name"), &format!("{path}/{options}/name"))?;
        check_name(&name, "option", path)?;
        let value = match e.get("value") {
            None => String::new(),
            Some(v) => scalar(v, &format!("{path}/{options}[name='{name}']/value"))?,
        };
        add_option(section, &name, Value::Option(value), path)?;
    }
    for e in array(o.get(lists), path)? {
        let e = object(e, path)?;
        let name = string(e.get("name"), &format!("{path}/{lists}/name"))?;
        check_name(&name, "list", path)?;
        let vpath = format!("{path}/{lists}[name='{name}']/value");
        let values = array(e.get("value"), &vpath)?
            .iter()
            .map(|v| scalar(v, &vpath))
            .collect::<Result<Vec<_>>>()?;
        // UCI has no empty lists: one without values is no list.
        if !values.is_empty() {
            add_option(section, &name, Value::List(values), path)?;
        }
    }
    Ok(())
}

fn add_option(section: &mut Section, name: &str, value: Value, path: &str) -> Result<()> {
    if section.get(name).is_some() {
        return Err(Error(format!("{path}: option {name} twice")));
    }
    section.options.push((name.to_string(), value));
    Ok(())
}

fn typed_package(name: &str, v: &Json) -> Result<View> {
    let path = format!("/{name}");
    let o = object(v, &path)?;
    let mut package = Package::new(name);
    let mut seen = HashSet::new();
    for (stype, entries) in o {
        let sections = if stype == EXTRA_SECTION {
            array(Some(entries), &path)?
                .iter()
                .map(|s| generic_section(s, &format!("{path}/{EXTRA_SECTION}")))
                .collect::<Result<Vec<_>>>()?
        } else if entries.is_array() && !stype.contains(':') && valid_type(stype) {
            // Section types are YANG identifiers here, e.g. bridge-vlan.
            array(Some(entries), &format!("{path}/{stype}"))?
                .iter()
                .map(|s| typed_section(stype, s, &path))
                .collect::<Result<Vec<_>>>()?
        } else {
            // Not a section list, e.g. a state container.
            continue;
        };
        for section in sections {
            if !seen.insert(section.name.clone()) {
                return Err(Error(format!(
                    "{path}: section {} twice (section names are unique across types)",
                    section.name
                )));
            }
            package.sections.push(section);
        }
    }
    Ok(View {
        package,
        ordering: Ordering::PerType,
    })
}

fn typed_section(stype: &str, v: &Json, path: &str) -> Result<Section> {
    let o = object(v, path)?;
    let name = string(o.get(SECTION_KEY), &format!("{path}/{stype}/{SECTION_KEY}"))?;
    check_name(&name, "section", path)?;
    let path = format!("{path}/{stype}[{SECTION_KEY}='{name}']");
    let mut section = Section::new(&name, stype);
    for (key, value) in o {
        if key == SECTION_KEY || key == EXTRA_OPTION || key == EXTRA_LIST {
            continue;
        }
        if !valid_name(key) {
            // Not an option, e.g. state data.
            continue;
        }
        let value = match value {
            Json::Array(a) if !(a.len() == 1 && a[0].is_null()) => Value::List(
                a.iter()
                    .map(|v| scalar(v, &format!("{path}/{key}")))
                    .collect::<Result<_>>()?,
            ),
            Json::Object(_) => continue,
            v => Value::Option(scalar(v, &format!("{path}/{key}"))?),
        };
        add_option(&mut section, key, value, &path)?;
    }
    extra_options(o, EXTRA_OPTION, EXTRA_LIST, &mut section, &path)?;
    Ok(section)
}
