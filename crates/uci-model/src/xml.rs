//! Writes UCI packages as the XML clixon loads into its datastores.
//!
//! A typed package becomes `<P xmlns="...">` with one element per section,
//! named after the section type. [`Placement`] says which sections and
//! options go into the catch-all lists instead: the importer moves there
//! whatever the module does not model or whose value its type rejects, so
//! that every UCI value is kept (see `clixon-uci-plugin`).

use std::collections::HashSet;
use std::fmt::Write;

use crate::{
    Package, Section, Value, EXTRA_LIST, EXTRA_OPTION, EXTRA_SECTION, SECTION_KEY, UCI_NS,
};

/// What of a typed package goes into the catch-all lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    /// Sections shown in `extra-section`.
    pub extra_sections: HashSet<String>,
    /// (section, option) shown in `extra-option` / `extra-list`.
    pub extra_options: HashSet<(String, String)>,
}

impl Placement {
    pub fn is_extra_section(&self, section: &str) -> bool {
        self.extra_sections.contains(section)
    }

    pub fn is_extra_option(&self, section: &str, option: &str) -> bool {
        self.extra_options
            .contains(&(section.to_string(), option.to_string()))
    }
}

/// XML text escaping for element content.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn leaf(out: &mut String, name: &str, value: &str) {
    let _ = write!(out, "<{name}>{}</{name}>", escape(value));
}

/// `<option>`/`<list>` entries of a generic section, or `extra-option` /
/// `extra-list` entries of a typed one.
fn named_value(out: &mut String, element_option: &str, element_list: &str, name: &str, v: &Value) {
    match v {
        Value::Option(value) => {
            let _ = write!(out, "<{element_option}>");
            leaf(out, "name", name);
            leaf(out, "value", value);
            let _ = write!(out, "</{element_option}>");
        }
        Value::List(values) => {
            let _ = write!(out, "<{element_list}>");
            leaf(out, "name", name);
            for value in values {
                leaf(out, "value", value);
            }
            let _ = write!(out, "</{element_list}>");
        }
    }
}

/// A section in the generic shape: `<element><name/><type/><option/>...`.
fn generic_section(out: &mut String, element: &str, s: &Section) {
    let _ = write!(out, "<{element}>");
    leaf(out, "name", &s.name);
    leaf(out, "type", &s.stype);
    for (name, v) in &s.options {
        named_value(out, "option", "list", name, v);
    }
    let _ = write!(out, "</{element}>");
}

/// One section of a typed package, without the package element.
pub fn typed_section(s: &Section, placement: &Placement) -> String {
    let mut out = String::new();
    if placement.is_extra_section(&s.name) {
        generic_section(&mut out, EXTRA_SECTION, s);
        return out;
    }
    let _ = write!(out, "<{}>", s.stype);
    leaf(&mut out, SECTION_KEY, &s.name);
    for (name, v) in &s.options {
        if placement.is_extra_option(&s.name, name) {
            named_value(&mut out, EXTRA_OPTION, EXTRA_LIST, name, v);
            continue;
        }
        match v {
            Value::Option(value) => leaf(&mut out, name, value),
            Value::List(values) => {
                for value in values {
                    leaf(&mut out, name, value);
                }
            }
        }
    }
    let _ = write!(out, "</{}>", s.stype);
    out
}

/// A typed package, `<P xmlns="ns">...</P>`, with the given sections only
/// (all if `only` is None).
pub fn typed_package(
    p: &Package,
    ns: &str,
    placement: &Placement,
    only: Option<&str>,
) -> String {
    let mut out = String::new();
    let _ = write!(out, "<{} xmlns=\"{}\">", p.name, escape(ns));
    for s in &p.sections {
        if only.is_none_or(|name| name == s.name) {
            out.push_str(&typed_section(s, placement));
        }
    }
    let _ = write!(out, "</{}>", p.name);
    out
}

/// The generic module's `<uci>` with the given packages.
pub fn generic_packages<'a>(packages: impl IntoIterator<Item = &'a Package>) -> String {
    let mut out = String::new();
    let _ = write!(out, "<uci xmlns=\"{UCI_NS}\">");
    for p in packages {
        out.push_str("<package>");
        leaf(&mut out, "name", &p.name);
        for s in &p.sections {
            generic_section(&mut out, "section", s);
        }
        out.push_str("</package>");
    }
    out.push_str("</uci>");
    out
}

/// The element a clixon rpc-error blames: its `bad-element`, else the last
/// node of its `error-path`, without prefix and predicates.
pub fn blamed_element(rpc_error: &str) -> Option<String> {
    if let Some(v) = element_text(rpc_error, "bad-element") {
        return Some(strip_prefix(v.trim()).to_string());
    }
    let path = element_text(rpc_error, "error-path")?;
    let last = path.trim().trim_end_matches('/').rsplit('/').next()?;
    let last = last.split('[').next().unwrap_or(last);
    let last = strip_prefix(last);
    (!last.is_empty()).then(|| last.to_string())
}

fn strip_prefix(s: &str) -> &str {
    s.rsplit(':').next().unwrap_or(s)
}

/// The text of the first `<name>` element, whatever its namespace prefix.
fn element_text<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = xml;
    loop {
        let start = rest.find('<')?;
        rest = &rest[start + 1..];
        let end = rest.find('>')?;
        let tag = &rest[..end];
        let tag_name = tag.split_whitespace().next().unwrap_or("");
        if strip_prefix(tag_name) == name && !tag.ends_with('/') {
            let body = &rest[end + 1..];
            let close = body.find("</")?;
            return Some(&body[..close]);
        }
        rest = &rest[end + 1..];
    }
}
