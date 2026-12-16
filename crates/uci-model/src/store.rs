//! Access to UCI: the [`UciStore`] trait, implemented by libuci in the
//! `uci` crate and by [`FakeStore`] for tests.

use std::collections::BTreeMap;

use crate::diff::{self, Op};
use crate::{Error, Package, Result};

pub trait UciStore {
    /// The packages there are, i.e. the files in the configuration
    /// directory, sorted.
    fn packages(&mut self) -> Result<Vec<String>>;

    /// The committed content of a package, read afresh.
    fn load(&mut self, package: &str) -> Result<Package>;

    /// Applies `ops` to the committed package and commits it: all of them
    /// or, on an error, none.
    fn apply(&mut self, package: &str, ops: &[Op]) -> Result<()>;
}

/// Packages in memory.
#[derive(Clone, Debug, Default)]
pub struct FakeStore {
    pub packages: BTreeMap<String, Package>,
    /// Number of successful [`UciStore::apply`] calls, per package.
    pub commits: BTreeMap<String, usize>,
}

impl FakeStore {
    pub fn new(packages: impl IntoIterator<Item = Package>) -> Self {
        FakeStore {
            packages: packages.into_iter().map(|p| (p.name.clone(), p)).collect(),
            commits: BTreeMap::new(),
        }
    }
}

impl UciStore for FakeStore {
    fn packages(&mut self) -> Result<Vec<String>> {
        Ok(self.packages.keys().cloned().collect())
    }

    fn load(&mut self, package: &str) -> Result<Package> {
        self.packages
            .get(package)
            .cloned()
            .ok_or_else(|| Error(format!("package {package} not found")))
    }

    fn apply(&mut self, package: &str, ops: &[Op]) -> Result<()> {
        let mut p = self.load(package)?;
        diff::apply(&mut p, ops)?;
        self.packages.insert(package.to_string(), p);
        *self.commits.entry(package.to_string()).or_default() += 1;
        Ok(())
    }
}
