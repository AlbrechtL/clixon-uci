//! clixon backend plugin that makes OpenWrt's UCI configuration available
//! over NETCONF, RESTCONF and the clixon CLI, with UCI as the single source
//! of truth.
//!
//! - At startup (`clixon_backend -s init`), [`BackendPlugin::reset`] names
//!   UCI's anonymous sections and loads all of UCI into running. clixon keeps
//!   no configuration of its own: running is UCI.
//! - A commit writes what changed to UCI (libuci, with a private delta
//!   directory), then runs `reload_config`, which tells procd which
//!   packages changed, as LuCI does. A failed or reverted commit, and
//!   confirmed-commit's rollback, write the previous configuration back.
//! - Changes to /etc/config made by anyone else (LuCI, `uci`, scripts) are
//!   seen through inotify and loaded into running. A candidate with edits of
//!   its own is rebased: its edits are replayed onto the new UCI content.
//!   Where it and the outside change touched the same option, its commit is
//!   rejected until the client discards or re-edits (see
//!   `uci_model::engine::rebase`).
//!
//! See the crate `uci_model` for the YANG mapping.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{c_int, CString};
use std::hash::{DefaultHasher, Hasher};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use clixon_plugin::sys::NETCONF_BASE_NAMESPACE;
use clixon_plugin::{
    export_backend_plugin, BackendPlugin, Error, Handle, Level, Result, RpcInput, Transaction,
};
use uci::Libuci;
use uci_model::engine::{self, overwrites, rebase, Import, Outside, Schema};
use uci_model::json::{self, Views};
use uci_model::store::UciStore;
use uci_model::{typed_module, valid_package_name, Package};

/// The UCI configuration directory, instead of /etc/config.
const CONFDIR_ENV: &str = "CLIXON_UCI_CONFDIR";
/// The command run after a commit, instead of /sbin/reload_config. Empty:
/// none.
const RELOAD_ENV: &str = "CLIXON_UCI_RELOAD";
/// The script that records renamed packages in reload_config's checksums.
const MD5_REFRESH_ENV: &str = "CLIXON_UCI_MD5_REFRESH";

const DEFAULT_CONFDIR: &str = "/etc/config";
const DEFAULT_RELOAD: &str = "/sbin/reload_config";
const DEFAULT_MD5_REFRESH: &str = "/usr/libexec/clixon-uci/md5-refresh";

/// Checksums of the package files, to tell whether UCI changed.
type Fingerprint = BTreeMap<String, u64>;

fn fingerprint(dir: &Path) -> Fingerprint {
    let mut fp = Fingerprint::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return fp;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !valid_package_name(&name) {
            continue;
        }
        if let Ok(content) = std::fs::read(entry.path()) {
            let mut h = DefaultHasher::new();
            h.write(&content);
            fp.insert(name, h.finish());
        }
    }
    fp
}

/// package.section.option, for messages.
fn format_paths(paths: &[engine::Path]) -> String {
    paths
        .iter()
        .map(|(p, s, o)| {
            if o.is_empty() {
                format!("{p}.{s}")
            } else {
                format!("{p}.{s}.{o}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The YANG modules clixon loaded, asked through the handle.
struct ClixonSchema {
    h: Handle,
    namespaces: RefCell<HashMap<String, Option<String>>>,
}

impl ClixonSchema {
    fn new(h: Handle) -> Self {
        ClixonSchema {
            h,
            namespaces: RefCell::new(HashMap::new()),
        }
    }
}

impl Schema for ClixonSchema {
    fn typed_namespace(&self, package: &str) -> Option<String> {
        self.namespaces
            .borrow_mut()
            .entry(package.to_string())
            .or_insert_with(|| self.h.module_namespace(&typed_module(package)))
            .clone()
    }

    fn check(&mut self, xml: &str) -> std::result::Result<(), String> {
        self.h.check_xml(xml)
    }
}

struct UciPlugin {
    store: Libuci,
    confdir: PathBuf,
    reload: Option<PathBuf>,
    md5_refresh: PathBuf,
    /// UCI as running shows it.
    mirror: BTreeMap<String, Package>,
    /// UCI's files when `mirror` was taken.
    fingerprint: Fingerprint,
    /// Changes made outside NETCONF while the candidate had edits.
    outside: Outside,
    /// Packages written by the transaction in progress.
    written: Vec<String>,
    /// Packages written and not yet announced to procd.
    pending_reload: BTreeSet<String>,
    inotify: Option<c_int>,
}

impl UciPlugin {
    fn new(h: Handle) -> Result<Self> {
        let confdir = std::env::var_os(CONFDIR_ENV).map_or(DEFAULT_CONFDIR.into(), PathBuf::from);
        let xmldb = h
            .option("CLICON_XMLDB_DIR")
            .ok_or_else(|| Error::msg("clixon option CLICON_XMLDB_DIR is not set"))?;
        let savedir = Path::new(&xmldb).join("uci-delta");
        let store = Libuci::open(&confdir, &savedir)?;
        let reload = match std::env::var_os(RELOAD_ENV) {
            Some(v) if v.is_empty() => None,
            Some(v) => Some(PathBuf::from(v)),
            None => Some(PathBuf::from(DEFAULT_RELOAD)),
        };
        let md5_refresh = std::env::var_os(MD5_REFRESH_ENV)
            .map_or(PathBuf::from(DEFAULT_MD5_REFRESH), PathBuf::from);
        Ok(UciPlugin {
            store,
            confdir,
            reload,
            md5_refresh,
            mirror: BTreeMap::new(),
            fingerprint: Fingerprint::new(),
            outside: Outside::default(),
            written: Vec::new(),
            pending_reload: BTreeSet::new(),
            inotify: None,
        })
    }

    /// Reads all of UCI, naming anonymous sections, and logs what it did.
    fn import(&mut self, h: Handle) -> Result<Import> {
        let mut schema = ClixonSchema::new(h);
        let imp = engine::import(&mut self.store, &mut schema, true)?;
        if !imp.renamed.is_empty() {
            for (package, ops) in &imp.renamed {
                h.log(
                    Level::Notice,
                    &format!("{package}: named {} anonymous section(s)", ops.len()),
                );
            }
            self.refresh_md5(h, imp.renamed.keys());
        }
        for note in imp.notes() {
            h.log(Level::Info, &note);
        }
        self.fingerprint = fingerprint(&self.confdir);
        Ok(imp)
    }

    /// Tells reload_config that renamed packages did not change, so that it
    /// does not restart their services.
    fn refresh_md5<'a>(&self, h: Handle, packages: impl Iterator<Item = &'a String>) {
        if !self.md5_refresh.exists() {
            return;
        }
        let status = Command::new(&self.md5_refresh).args(packages).status();
        if !matches!(status, Ok(s) if s.success()) {
            h.log(
                Level::Warning,
                &format!("{} failed: {status:?}", self.md5_refresh.display()),
            );
        }
    }

    /// Loads changes made to UCI outside NETCONF into running.
    fn sync_outside(&mut self, h: Handle) -> Result<()> {
        if fingerprint(&self.confdir) == self.fingerprint {
            return Ok(());
        }
        let imp = self.import(h)?;
        if imp.packages == self.mirror {
            return Ok(());
        }
        let changed: Vec<&String> = imp
            .packages
            .iter()
            .filter(|(name, p)| self.mirror.get(*name) != Some(p))
            .map(|(name, _)| name)
            .chain(self.mirror.keys().filter(|n| !imp.packages.contains_key(*n)))
            .collect();
        h.log(
            Level::Notice,
            &format!(
                "UCI changed outside NETCONF, loading {}",
                changed
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
        let dirty = h.db_modified("candidate");
        if dirty {
            let candidate = json::parse(&h.db_json("candidate")?)?;
            let (rebased, conflicts) = rebase(&self.mirror, &candidate, &imp.packages);
            let mut schema = ClixonSchema::new(h);
            let (xml, _) = engine::render(&rebased, &mut schema);
            h.db_put_xml("candidate", &xml, true)?;
            if !conflicts.is_empty() {
                h.log(
                    Level::Warning,
                    &format!(
                        "the candidate and an outside change both changed {}",
                        format_paths(&conflicts.iter().cloned().collect::<Vec<_>>())
                    ),
                );
            }
            self.outside.conflicts.extend(conflicts);
        }
        h.db_put_xml("running", &imp.xml, true)?;
        if !dirty {
            h.db_copy("running", "candidate")?;
            self.outside.clear();
        }
        self.mirror = imp.packages;
        Ok(())
    }

    fn reload_mirror(&mut self, packages: &[String]) -> Result<()> {
        for name in packages {
            match self.store.load(name) {
                Ok(p) => {
                    self.mirror.insert(name.clone(), p);
                }
                Err(_) => {
                    self.mirror.remove(name);
                }
            }
        }
        self.fingerprint = fingerprint(&self.confdir);
        Ok(())
    }

    fn views(tx: &Transaction) -> Result<(Views, Views)> {
        let src = json::parse(&tx.src_json()?)?;
        let target = json::parse(&tx.target_json()?)?;
        Ok((src, target))
    }
}

impl BackendPlugin for UciPlugin {
    fn observed_rpcs(&self) -> Vec<(&'static str, &'static str)> {
        vec![
            (NETCONF_BASE_NAMESPACE, "discard-changes"),
            (NETCONF_BASE_NAMESPACE, "edit-config"),
        ]
    }

    /// Conflicts between the candidate and outside changes concern edits
    /// made before the outside change. A discarded candidate, or one that
    /// is still running's copy when an edit starts, has none.
    fn observe_rpc(&mut self, h: Handle, name: &str, _input: &RpcInput) -> Result<()> {
        if self.outside.is_empty() {
            return Ok(());
        }
        if name == "discard-changes" || !h.db_modified("candidate") {
            self.outside.clear();
        }
        Ok(())
    }

    fn reset(&mut self, h: Handle, db: &str) -> Result<()> {
        let imp = self.import(h)?;
        h.db_put_xml(db, &imp.xml, false)?;
        h.log(
            Level::Notice,
            &format!("loaded {} UCI package(s) into {db}", imp.packages.len()),
        );
        self.mirror = imp.packages;
        Ok(())
    }

    fn start(&mut self, h: Handle) -> Result<()> {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(Error::msg(format!(
                "inotify_init1: {}",
                std::io::Error::last_os_error()
            )));
        }
        let path = CString::new(self.confdir.as_os_str().as_bytes()).map_err(Error::msg)?;
        let mask = libc::IN_CLOSE_WRITE
            | libc::IN_MOVED_TO
            | libc::IN_MOVED_FROM
            | libc::IN_CREATE
            | libc::IN_DELETE;
        if unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) } < 0 {
            let e = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(Error::msg(format!(
                "inotify_add_watch {}: {e}",
                self.confdir.display()
            )));
        }
        h.register_fd(fd, "UCI configuration directory")?;
        self.inotify = Some(fd);
        Ok(())
    }

    fn exit(&mut self, _h: Handle) -> Result<()> {
        if let Some(fd) = self.inotify.take() {
            unsafe { libc::close(fd) };
        }
        Ok(())
    }

    fn fd_event(&mut self, h: Handle, fd: c_int) -> Result<()> {
        let mut buf = [0u8; 4096];
        while unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
        self.sync_outside(h)
    }

    fn trans_begin(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        self.written.clear();
        if fingerprint(&self.confdir) != self.fingerprint {
            // Running is about to be reloaded from UCI (fd_event); a commit
            // against the old one could undo what changed.
            return Err(Error::msg(
                "UCI was changed outside NETCONF a moment ago and is being reloaded; \
                 please retry",
            ));
        }
        Ok(())
    }

    fn trans_validate(&mut self, h: Handle, tx: &Transaction) -> Result<()> {
        let (_, target) = Self::views(tx)?;
        let schema = ClixonSchema::new(h);
        engine::validate(&mut self.store, &schema, &target)?;
        let clash = overwrites(&self.outside, &self.mirror, &target);
        if !clash.is_empty() {
            return Err(Error::msg(format!(
                "{} changed outside NETCONF after the candidate changed it too; \
                 committing would overwrite that. Use discard-changes and edit \
                 again, or set the value UCI has now.",
                format_paths(&clash)
            )));
        }
        Ok(())
    }

    fn trans_commit(&mut self, _h: Handle, tx: &Transaction) -> Result<()> {
        let (src, target) = Self::views(tx)?;
        let written = engine::commit(&mut self.store, &src, &target)?;
        self.reload_mirror(&written)?;
        self.pending_reload.extend(written.iter().cloned());
        self.written = written;
        Ok(())
    }

    fn trans_revert(&mut self, _h: Handle, tx: &Transaction) -> Result<()> {
        let (src, target) = Self::views(tx)?;
        let written = engine::commit(&mut self.store, &target, &src)?;
        self.reload_mirror(&written)?;
        Ok(())
    }

    fn trans_commit_done(&mut self, h: Handle, _tx: &Transaction) -> Result<()> {
        if self.pending_reload.is_empty() {
            return Ok(());
        }
        let packages: Vec<String> = std::mem::take(&mut self.pending_reload).into_iter().collect();
        h.log(
            Level::Notice,
            &format!("committed to UCI: {}", packages.join(", ")),
        );
        if let Some(reload) = &self.reload {
            match Command::new(reload).status() {
                Ok(s) if s.success() => {}
                other => h.log(
                    Level::Warning,
                    &format!("{} failed: {other:?}", reload.display()),
                ),
            }
        }
        Ok(())
    }

    // Neither of these touches a datastore: they run inside clixon's
    // commit. Changes UCI saw meanwhile come with their inotify event.
    fn trans_end(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        if !self.written.is_empty() {
            // Running and candidate are the committed target now.
            self.outside.clear();
            self.written.clear();
        }
        Ok(())
    }

    fn trans_abort(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        self.written.clear();
        Ok(())
    }
}

export_backend_plugin!("clixon-uci", UciPlugin::new);
