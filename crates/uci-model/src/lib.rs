//! The UCI configuration model and its mapping to YANG.
//!
//! UCI is the single source of truth. clixon's running datastore is a mirror
//! of it: [`xml`] turns UCI packages into the XML clixon loads, [`json`]
//! reads the RFC 7951 JSON of a datastore tree back into packages, and
//! [`diff`] computes the UCI operations that turn the current UCI state into
//! a target. [`naming`] gives anonymous sections stable names, and [`store`]
//! abstracts libuci, with an in-memory fake for tests.
//!
//! # YANG mapping
//!
//! A *typed* package `P` has a module `openwrt-P` with a top-level container
//! `P`. Every section type `T` it models is a list `T` in it, keyed by the
//! leaf `section-name`. A UCI option is a leaf with the option's name, a UCI
//! list a leaf-list. Options the module does not model, or whose value does
//! not fit its type, are kept in `extra-option` / `extra-list`, sections of
//! types the module does not model in `extra-section`. UCI names consist of
//! letters, digits and `_`, so the hyphenated names can never clash with
//! them.
//!
//! Every other package appears in the generic module `openwrt-uci`:
//! `/uci/package[name]/section[name]` with `type`, `option[name]/value` and
//! `list[name]/value`.

pub mod diff;
pub mod engine;
pub mod json;
pub mod naming;
pub mod store;
pub mod xml;

use std::fmt;

/// Namespace of the generic module `openwrt-uci`.
pub const UCI_NS: &str = "urn:openwrt:yang:uci";
/// Name of the generic module.
pub const UCI_MODULE: &str = "openwrt-uci";
/// Prefix of the typed modules: `openwrt-<package>`.
pub const TYPED_MODULE_PREFIX: &str = "openwrt-";

/// Key leaf of a typed section list.
pub const SECTION_KEY: &str = "section-name";
/// Catch-all lists of a typed section and package.
pub const EXTRA_OPTION: &str = "extra-option";
pub const EXTRA_LIST: &str = "extra-list";
pub const EXTRA_SECTION: &str = "extra-section";

/// The YANG module of a typed package.
pub fn typed_module(package: &str) -> String {
    format!("{TYPED_MODULE_PREFIX}{package}")
}

/// The value of a UCI option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// `option name 'value'`
    Option(String),
    /// `list name 'a'`, `list name 'b'`
    List(Vec<String>),
}

impl Value {
    /// Whether two values mean the same to the services that read them:
    /// netifd, fw4 and the shell's config_get/config_list_foreach treat a
    /// one-element list and an option alike. A typed leaf-list that holds
    /// one value read from an option must not turn it into a list.
    pub fn equivalent(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Option(a), Value::List(b)) | (Value::List(b), Value::Option(a)) => {
                b.len() == 1 && b[0] == *a
            }
            _ => self == other,
        }
    }
}

/// A UCI section. Options keep the order UCI has them in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub stype: String,
    /// Whether UCI has the section without a name (`config rule`), under an
    /// automatic name like `cfg0a1b2c`. See [`naming`].
    pub anonymous: bool,
    pub options: Vec<(String, Value)>,
}

impl Section {
    pub fn new(name: &str, stype: &str) -> Self {
        Section {
            name: name.to_string(),
            stype: stype.to_string(),
            anonymous: false,
            options: Vec::new(),
        }
    }

    pub fn get(&self, option: &str) -> Option<&Value> {
        self.options
            .iter()
            .find(|(name, _)| name == option)
            .map(|(_, v)| v)
    }

    /// Sets an option, keeping its place if it exists.
    pub fn set(&mut self, option: &str, value: Value) {
        match self.options.iter_mut().find(|(name, _)| name == option) {
            Some((_, v)) => *v = value,
            None => self.options.push((option.to_string(), value)),
        }
    }

    pub fn remove(&mut self, option: &str) {
        self.options.retain(|(name, _)| name != option);
    }

    /// Builder for tests and examples.
    pub fn with(mut self, option: &str, value: &str) -> Self {
        self.set(option, Value::Option(value.to_string()));
        self
    }

    /// Builder for tests and examples.
    pub fn with_list(mut self, option: &str, values: &[&str]) -> Self {
        self.set(
            option,
            Value::List(values.iter().map(|v| v.to_string()).collect()),
        );
        self
    }
}

/// A UCI package: the content of one file in /etc/config.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Package {
    pub name: String,
    pub sections: Vec<Section>,
}

impl Package {
    pub fn new(name: &str) -> Self {
        Package {
            name: name.to_string(),
            sections: Vec::new(),
        }
    }

    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.name == name)
    }

    pub fn section_mut(&mut self, name: &str) -> Option<&mut Section> {
        self.sections.iter_mut().find(|s| s.name == name)
    }

    /// Builder for tests and examples.
    pub fn with(mut self, section: Section) -> Self {
        self.sections.push(section);
        self
    }

    /// Whether the two packages hold the same configuration, ignoring
    /// the anonymous flag and treating equivalent values alike (see
    /// [`Value::equivalent`]) if `lenient`. Section order counts within
    /// each type, and across types only for `ordering` [`Ordering::Global`].
    pub fn same_as(&self, other: &Package, ordering: Ordering, lenient: bool) -> bool {
        if self.sections.len() != other.sections.len() {
            return false;
        }
        let order = |p: &Package| -> Vec<(String, String)> {
            let mut v: Vec<_> = p
                .sections
                .iter()
                .map(|s| (s.stype.clone(), s.name.clone()))
                .collect();
            if ordering == Ordering::PerType {
                // Stable: keeps the order within each type.
                v.sort_by(|a, b| a.0.cmp(&b.0));
            }
            v
        };
        if order(self) != order(other) {
            return false;
        }
        self.sections.iter().all(|a| {
            let Some(b) = other.section(&a.name) else {
                return false;
            };
            a.options.len() == b.options.len()
                && a.options.iter().all(|(name, va)| match b.get(name) {
                    Some(vb) if lenient => va.equivalent(vb),
                    Some(vb) => va == vb,
                    None => false,
                })
        })
    }
}

/// Which section order a YANG view of a package determines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ordering {
    /// The generic module: one list of all sections, in UCI's order.
    Global,
    /// A typed module: one list per section type. The order within each
    /// type is UCI's; the interleaving of types is UCI's business.
    PerType,
}

/// A package as one of the YANG modules shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub package: Package,
    pub ordering: Ordering,
}

impl View {
    /// Typed views treat equivalent values alike (see [`Value::equivalent`]);
    /// the generic one shows options and lists as they are.
    pub fn lenient(&self) -> bool {
        self.ordering == Ordering::PerType
    }
}

/// Whether `s` is a valid UCI section or option name: letters, digits, `_`.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// Whether `s` is a valid UCI package name: letters, digits, `_`, `-`.
pub fn valid_package_name(s: &str) -> bool {
    !s.is_empty()
        && s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// Whether `s` is a valid UCI section type: printable ASCII, no spaces.
pub fn valid_type(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| (33..=126).contains(&c))
}

/// Error of this crate: a message for the NETCONF client or the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl Error {
    pub fn msg(m: impl fmt::Display) -> Self {
        Error(m.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
