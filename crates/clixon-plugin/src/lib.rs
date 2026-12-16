//! Safe interface for clixon backend plugins.
//!
//! Copied from clixon-switch-rs (commit d7635ef) and extended for
//! clixon-uci: [`BackendPlugin::reset`], the transaction begin, commit-done,
//! end and abort callbacks, datastore access ([`Handle::db_put_xml`] and
//! friends), YANG module lookup, XML validation ([`Handle::check_xml`]) and
//! file descriptors in clixon's event loop ([`Handle::register_fd`]).
//!
//! A plugin implements [`BackendPlugin`] and exports itself with
//! [`export_backend_plugin!`], which defines the `clixon_plugin_init` symbol
//! that clixon_backend looks up after dlopen().
//!
//! RPCs the plugin names in [`BackendPlugin::rpcs`] are registered with
//! clixon at load time and handed to [`BackendPlugin::rpc`].
//!
//! Every callback runs inside `catch_unwind`. A returned [`Error`] or a panic
//! is reported through `clixon_err` and fails the callback with -1; in a
//! transaction clixon turns that into an rpc-error for the client, and the
//! backend keeps running.
//!
//! clixon_backend is single-threaded, so callbacks never run concurrently.

use std::ffi::{c_char, c_int, CStr, CString};
use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::ptr;
use std::sync::{Mutex, PoisonError};

pub use clixon_sys as sys;

/// The clixon handle passed to every callback.
#[derive(Clone, Copy)]
pub struct Handle(sys::clixon_handle);

// clixon_backend is single-threaded and the handle lives for the whole
// process, so a plugin may keep it in its state, which sits in a static.
unsafe impl Send for Handle {}

#[derive(Debug, Clone, Copy)]
pub enum Level {
    Error,
    Warning,
    Notice,
    Info,
    Debug,
}

impl Handle {
    /// Logs through clixon, i.e. to syslog, stderr or a file as selected
    /// with clixon_backend -l.
    pub fn log(self, level: Level, message: &str) {
        let level = match level {
            Level::Error => sys::LOG_ERR,
            Level::Warning => sys::LOG_WARNING,
            Level::Notice => sys::LOG_NOTICE,
            Level::Info => sys::LOG_INFO,
            Level::Debug => sys::LOG_DEBUG,
        };
        let message = c_string(message);
        // Never pass the message itself as the format.
        unsafe {
            sys::clixon_log_fn(
                self.0,
                1,
                level,
                ptr::null_mut(),
                c"%s".as_ptr(),
                message.as_ptr(),
            );
        }
    }

    /// A clixon option from clixon.xml or the command line, e.g.
    /// "CLICON_XMLDB_DIR". None if it is not set.
    pub fn option(self, name: &str) -> Option<String> {
        let name = c_string(name);
        let value = unsafe { sys::clicon_option_str(self.0, name.as_ptr()) };
        if value.is_null() {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(value) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    /// The namespace of the YANG module `name`, if clixon loaded it.
    pub fn module_namespace(self, name: &str) -> Option<String> {
        let name = c_string(name);
        unsafe {
            let yspec = sys::clicon_dbspec_yang(self.0);
            if yspec.is_null() {
                return None;
            }
            let module = sys::yang_find_module_by_name(yspec, name.as_ptr());
            if module.is_null() {
                return None;
            }
            let ns = sys::yang_find_mynamespace(module);
            (!ns.is_null()).then(|| CStr::from_ptr(ns).to_string_lossy().into_owned())
        }
    }

    /// Parses `xml` (top-level elements with namespaces), binds it to the
    /// loaded YANG and checks the leaves' values (types, ranges, patterns;
    /// not must, mandatory or leafref). Err is clixon's rpc-error as XML.
    pub fn check_xml(self, xml: &str) -> std::result::Result<(), String> {
        let tree = match self.parse_bound(xml) {
            Ok(tree) => tree,
            Err(e) => return Err(e),
        };
        let mut xret: *mut sys::cxobj = ptr::null_mut();
        let rc = unsafe { sys::xml_yang_validate_add(self.0, tree.0, &mut xret) };
        let result = match rc {
            1 => Ok(()),
            0 => Err(xml_string(xret)),
            _ => Err(String::from("<rpc-error><error-message>validation failed</error-message></rpc-error>")),
        };
        if !xret.is_null() {
            unsafe { sys::xml_free(xret) };
        }
        result
    }

    /// Parses `xml` and binds it to the loaded YANG. Err is the rpc-error.
    fn parse_bound(self, xml: &str) -> std::result::Result<Tree, String> {
        let text = c_string(xml);
        let mut xt: *mut sys::cxobj = ptr::null_mut();
        let mut xerr: *mut sys::cxobj = ptr::null_mut();
        let rc = unsafe {
            sys::clixon_xml_parse_string1(
                self.0,
                text.as_ptr(),
                sys::YB_MODULE,
                sys::clicon_dbspec_yang(self.0),
                &mut xt,
                &mut xerr,
            )
        };
        let tree = Tree(xt);
        if rc == 1 {
            return Ok(tree);
        }
        let message = if xerr.is_null() {
            String::from("<rpc-error><error-message>cannot parse XML</error-message></rpc-error>")
        } else {
            let m = xml_string(xerr);
            unsafe { sys::xml_free(xerr) };
            m
        };
        Err(message)
    }

    /// Writes `xml` (top-level elements with namespaces) into datastore
    /// `db`: merged into it, or replacing all of it. Outside a transaction:
    /// no plugin callbacks run.
    pub fn db_put_xml(self, db: &str, xml: &str, replace: bool) -> Result<()> {
        let tree = self.parse_bound(xml).map_err(Error)?;
        unsafe { sys::xml_name_set(tree.0, c"config".as_ptr()) };
        let cbret = CBuf::new()?;
        let db_name = c_string(db);
        let op = if replace { sys::OP_REPLACE } else { sys::OP_MERGE };
        let rc = unsafe {
            sys::xmldb_put(
                self.0,
                db_name.as_ptr(),
                op,
                tree.0,
                sys::clicon_username_get(self.0),
                cbret.0,
            )
        };
        match rc {
            1 => Ok(()),
            0 => Err(Error(format!("{db}: {}", cbret.to_string_lossy()))),
            _ => Err(Error(format!("{db}: cannot write the datastore"))),
        }
    }

    /// The content of datastore `db`, as RFC 7951 JSON (as
    /// [`Transaction::src_json`]).
    pub fn db_json(self, db: &str) -> Result<String> {
        let name = c_string(db);
        let mut xt: *mut sys::cxobj = ptr::null_mut();
        let rc = unsafe {
            sys::xmldb_get(self.0, name.as_ptr(), ptr::null_mut(), c"/".as_ptr(), &mut xt)
        };
        let tree = Tree(xt);
        if rc < 0 {
            return Err(Error(format!("cannot read datastore {db}")));
        }
        tree_json(tree.0)
    }

    /// Whether datastore `db` (i.e. candidate) has edits not yet committed.
    pub fn db_modified(self, db: &str) -> bool {
        let db = c_string(db);
        let de = unsafe { sys::xmldb_find(self.0, db.as_ptr()) };
        !de.is_null() && unsafe { sys::xmldb_modified_get(de) } != 0
    }

    /// Copies datastore `from` to `to`, e.g. running to candidate.
    pub fn db_copy(self, from: &str, to: &str) -> Result<()> {
        let (f, t) = (c_string(from), c_string(to));
        if unsafe { sys::xmldb_copy(self.0, f.as_ptr(), t.as_ptr()) } < 0 {
            return Err(Error(format!("cannot copy {from} to {to}")));
        }
        Ok(())
    }

    /// Watches `fd` in clixon's event loop: whenever it is readable,
    /// [`BackendPlugin::fd_event`] runs.
    pub fn register_fd(self, fd: c_int, what: &str) -> Result<()> {
        // clixon keeps the description for its debug output.
        let what = c_string(what).into_raw();
        let rc = unsafe { sys::clixon_event_reg_fd(fd, __private::fd_event, self.0, what) };
        if rc < 0 {
            return Err(Error(format!("cannot watch fd {fd}")));
        }
        Ok(())
    }

    /// Registers [`__private::rpc`] as the handler of the RPC `name` in
    /// namespace `ns`.
    fn register_rpc(self, ns: &str, name: &str) -> bool {
        self.register_rpc_with(ns, name, __private::rpc)
    }

    fn register_rpc_with(self, ns: &str, name: &str, cb: sys::clicon_rpc_cb) -> bool {
        let ns = c_string(ns);
        // The name comes back as regarg on every call, so it lives for the
        // lifetime of the process, like the registration.
        let regarg = c_string(name).into_raw();
        let rc = unsafe { sys::rpc_callback_register(self.0, cb, regarg.cast(), ns.as_ptr(), regarg) };
        rc >= 0
    }

    /// Sets the clixon error that the failing callback reports.
    fn error(self, plugin: &CStr, message: &str) {
        let message = c_string(message);
        unsafe {
            sys::clixon_err_fn(
                self.0,
                plugin.as_ptr(),
                0,
                sys::OE_PLUGIN,
                0,
                ptr::null_mut(),
                c"%s".as_ptr(),
                message.as_ptr(),
            );
        }
    }
}

/// Error returned by plugin callbacks. Converts from any
/// [`std::error::Error`], so `?` works on them.
pub struct Error(String);

impl Error {
    pub fn msg(message: impl fmt::Display) -> Self {
        Error(message.to_string())
    }
}

impl<E: std::error::Error> From<E> for Error {
    fn from(e: E) -> Self {
        Error(e.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A commit in progress: the datastore tree before (src) and after (target).
pub struct Transaction(sys::transaction_data);

impl Transaction {
    /// The current configuration, as RFC 7951 JSON. Empty if there is none.
    pub fn src_json(&self) -> Result<String> {
        tree_json(unsafe { sys::transaction_src(self.0) })
    }

    /// The configuration being committed, as RFC 7951 JSON. Empty if the
    /// commit deletes everything.
    pub fn target_json(&self) -> Result<String> {
        tree_json(unsafe { sys::transaction_target(self.0) })
    }
}

fn tree_json(tree: *mut sys::cxobj) -> Result<String> {
    if tree.is_null() {
        return Ok(String::new());
    }
    let buf = CBuf::new()?;
    // skiptop: the top node is the datastore's <config>, not data. The
    // vec variant prints its children as members of one JSON object;
    // clixon_json2cbuf would print one object per child, comma-separated.
    let mut vec = [tree];
    if unsafe { sys::xml2json_cbuf_vec(buf.0, vec.as_mut_ptr(), vec.len(), 0, 1) } < 0 {
        return Err(Error::msg("xml2json_cbuf_vec failed"));
    }
    Ok(buf.to_string_lossy())
}

struct CBuf(*mut sys::cbuf);

impl CBuf {
    fn new() -> Result<Self> {
        let cb = unsafe { sys::cbuf_new() };
        if cb.is_null() {
            return Err(Error::msg("cbuf_new failed"));
        }
        Ok(CBuf(cb))
    }

    fn to_string_lossy(&self) -> String {
        unsafe { CStr::from_ptr(sys::cbuf_get(self.0)) }
            .to_string_lossy()
            .into_owned()
    }
}

impl Drop for CBuf {
    fn drop(&mut self) {
        unsafe { sys::cbuf_free(self.0) }
    }
}

/// An XML tree clixon allocated, freed on drop.
struct Tree(*mut sys::cxobj);

impl Drop for Tree {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sys::xml_free(self.0) };
        }
    }
}

/// `x` printed as XML.
fn xml_string(x: *mut sys::cxobj) -> String {
    let Ok(cb) = CBuf::new() else {
        return String::new();
    };
    unsafe {
        sys::clixon_xml2cbuf1(
            cb.0,
            x,
            0,
            0,
            ptr::null(),
            -1,
            0,
            0,
            sys::WITHDEFAULTS_REPORT_ALL,
        )
    };
    cb.to_string_lossy()
}

/// The tree that state data is added to in [`BackendPlugin::statedata`].
pub struct StateTree(*mut sys::cxobj);

impl StateTree {
    /// Parses `xml` (with namespaces, e.g.
    /// `<interfaces xmlns="http://openconfig.net/yang/interfaces">...`) and
    /// merges it into the tree. clixon binds it to YANG afterwards.
    pub fn add_xml(&mut self, xml: &str) -> Result<()> {
        let xml = CString::new(xml).map_err(Error::msg)?;
        let rc = unsafe {
            sys::clixon_xml_parse_string1(
                ptr::null_mut(),
                xml.as_ptr(),
                sys::YB_NONE,
                ptr::null_mut(),
                &mut self.0,
                ptr::null_mut(),
            )
        };
        if rc < 0 {
            return Err(Error::msg("cannot parse state data XML"));
        }
        Ok(())
    }
}

/// The input of an RPC: the children of its element below `<rpc>`.
pub struct RpcInput(*mut sys::cxobj);

impl RpcInput {
    /// The value of the input leaf `name`. None if it is missing or empty.
    pub fn leaf(&self, name: &str) -> Option<String> {
        let name = c_string(name);
        let body = unsafe { sys::xml_find_body(self.0, name.as_ptr()) };
        if body.is_null() {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(body) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}

/// How an RPC failed. The client gets it as an rpc-error of type
/// application, with the message as error-message.
#[derive(Debug)]
pub enum RpcError {
    /// error-tag invalid-value: the input is not acceptable.
    InvalidValue(String),
    /// error-tag access-denied: the caller may not do this.
    AccessDenied(String),
    /// error-tag operation-failed: anything else.
    Failed(String),
}

impl<E: std::error::Error> From<E> for RpcError {
    fn from(e: E) -> Self {
        RpcError::Failed(e.to_string())
    }
}

/// Callbacks of a backend plugin. All have a no-op default.
pub trait BackendPlugin: Send {
    /// The RPCs the plugin handles, as (YANG namespace, RPC name). Each is
    /// registered with clixon once, when the plugin is loaded, and handed to
    /// [`BackendPlugin::rpc`].
    fn rpcs(&self) -> Vec<(&'static str, &'static str)> {
        Vec::new()
    }

    /// RPCs, often clixon's own such as discard-changes, the plugin wants
    /// to see before they run, as (YANG namespace, RPC name). Plugins are
    /// loaded before clixon registers its own RPC handlers, so the plugin's
    /// [`BackendPlugin::observe_rpc`] runs first, writes no reply, and the
    /// handler runs after it.
    fn observed_rpcs(&self) -> Vec<(&'static str, &'static str)> {
        Vec::new()
    }

    /// An RPC of [`BackendPlugin::observed_rpcs`] is about to run.
    fn observe_rpc(&mut self, _h: Handle, _name: &str, _input: &RpcInput) -> Result<()> {
        Ok(())
    }

    /// Runs the RPC `name`, one of [`BackendPlugin::rpcs`]. Ok replies
    /// `<ok/>`.
    fn rpc(
        &mut self,
        _h: Handle,
        name: &str,
        _input: &RpcInput,
    ) -> std::result::Result<(), RpcError> {
        Err(RpcError::Failed(format!("{name} is not implemented")))
    }

    /// Called once, after all plugins are loaded and before the startup
    /// configuration is committed.
    fn start(&mut self, _h: Handle) -> Result<()> {
        Ok(())
    }

    /// Called when clixon_backend exits.
    fn exit(&mut self, _h: Handle) -> Result<()> {
        Ok(())
    }

    /// Called at startup, with the startup modes init and none, to add
    /// configuration from the system to datastore `db` (with
    /// [`Handle::db_put_xml`]). clixon validates it and merges it into
    /// running, without a commit.
    fn reset(&mut self, _h: Handle, _db: &str) -> Result<()> {
        Ok(())
    }

    /// Starts a transaction. An error rejects it.
    fn trans_begin(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        Ok(())
    }

    /// Checks the target configuration. An error rejects the commit before
    /// anything is applied.
    fn trans_validate(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        Ok(())
    }

    /// Applies the target configuration. An error aborts the commit, and
    /// clixon calls [`BackendPlugin::trans_revert`] on the plugins that had
    /// already committed.
    fn trans_commit(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        Ok(())
    }

    /// Restores the src configuration after a failed commit.
    fn trans_revert(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        Ok(())
    }

    /// Called once every plugin has committed.
    fn trans_commit_done(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        Ok(())
    }

    /// Called when a transaction has ended successfully, running updated.
    fn trans_end(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        Ok(())
    }

    /// Called when a transaction was aborted, e.g. failed validation.
    fn trans_abort(&mut self, _h: Handle, _tx: &Transaction) -> Result<()> {
        Ok(())
    }

    /// A file descriptor registered with [`Handle::register_fd`] is
    /// readable. Runs between client requests, never inside a transaction.
    fn fd_event(&mut self, _h: Handle, _fd: c_int) -> Result<()> {
        Ok(())
    }

    /// Adds operational state for a get request. `xpath` narrows what the
    /// client asked for; adding more is allowed, clixon filters.
    fn statedata(
        &mut self,
        _h: Handle,
        _xpath: Option<&str>,
        _state: &mut StateTree,
    ) -> Result<()> {
        Ok(())
    }
}

/// Defines `clixon_plugin_init` for a [`BackendPlugin`].
///
/// `$name` is the plugin name in clixon's logs, `$init` a
/// `fn(Handle) -> Result<P>` that creates the plugin.
///
/// ```ignore
/// clixon_plugin::export_backend_plugin!("clixon-switch", SwitchPlugin::new);
/// ```
#[macro_export]
macro_rules! export_backend_plugin {
    ($name:literal, $init:path) => {
        #[no_mangle]
        pub unsafe extern "C" fn clixon_plugin_init(
            h: $crate::sys::clixon_handle,
        ) -> *mut $crate::sys::clixon_plugin_api {
            $crate::__private::init(h, $name, |h| {
                $init(h).map(|p| {
                    ::std::boxed::Box::new(p) as ::std::boxed::Box<dyn $crate::BackendPlugin>
                })
            })
        }
    };
}

#[doc(hidden)]
pub mod __private {
    use super::*;

    static PLUGIN: Mutex<Option<Registered>> = Mutex::new(None);

    struct Registered {
        name: CString,
        plugin: Box<dyn BackendPlugin>,
    }

    pub fn init(
        h: sys::clixon_handle,
        name: &str,
        create: impl FnOnce(Handle) -> Result<Box<dyn BackendPlugin>>,
    ) -> *mut sys::clixon_plugin_api {
        let handle = Handle(h);
        let name = c_string(name);

        let created = panic::catch_unwind(AssertUnwindSafe(|| create(handle)));
        let plugin = match created {
            Ok(Ok(plugin)) => plugin,
            Ok(Err(e)) => {
                handle.error(&name, &format!("init: {e}"));
                return ptr::null_mut();
            }
            Err(payload) => {
                handle.error(&name, &format!("init: panic: {}", panic_message(&*payload)));
                return ptr::null_mut();
            }
        };

        let mut api = Box::new(sys::clixon_plugin_api {
            ca_name: [0; sys::MAXPATHLEN],
            ca_init: Some(clixon_plugin_init_unused),
            ca_start: Some(start),
            ca_exit: Some(exit),
            ca_extension: None,
            ca_yang_mount: None,
            ca_yang_patch: None,
            ca_errmsg: None,
            ca_version: None,
            ca_userdef: None,
            u: sys::backend_api {
                cb_pre_daemon: None,
                cb_daemon: None,
                cb_reset: Some(reset),
                cb_statedata: Some(statedata),
                cb_system_only: None,
                cb_lockdb: None,
                cb_trans_begin: Some(trans_begin),
                cb_trans_validate: Some(trans_validate),
                cb_trans_complete: None,
                cb_trans_commit: Some(trans_commit),
                cb_trans_commit_done: Some(trans_commit_done),
                cb_trans_commit_failed: None,
                cb_trans_revert: Some(trans_revert),
                cb_trans_end: Some(trans_end),
                cb_trans_abort: Some(trans_abort),
                cb_datastore_upgrade: None,
            },
        });
        let bytes = name.as_bytes();
        let len = bytes.len().min(sys::MAXPATHLEN - 1);
        for (dst, src) in api.ca_name.iter_mut().zip(&bytes[..len]) {
            *dst = *src as c_char;
        }

        for (ns, rpc_name) in plugin.rpcs() {
            if !handle.register_rpc(ns, rpc_name) {
                handle.error(&name, &format!("init: cannot register RPC {rpc_name}"));
                return ptr::null_mut();
            }
        }
        for (ns, rpc_name) in plugin.observed_rpcs() {
            if !handle.register_rpc_with(ns, rpc_name, observe) {
                handle.error(&name, &format!("init: cannot observe RPC {rpc_name}"));
                return ptr::null_mut();
            }
        }

        *PLUGIN.lock().unwrap_or_else(PoisonError::into_inner) = Some(Registered { name, plugin });
        // clixon keeps using the struct for the lifetime of the process.
        Box::into_raw(api)
    }

    /// ca_init is informational: clixon has already called the exported
    /// symbol by the time it reads the struct.
    unsafe extern "C" fn clixon_plugin_init_unused(
        _h: sys::clixon_handle,
    ) -> *mut sys::clixon_plugin_api {
        ptr::null_mut()
    }

    /// Runs `f` on the registered plugin, turning errors and panics into
    /// a clixon error and -1.
    fn call(
        h: sys::clixon_handle,
        what: &str,
        f: impl FnOnce(&mut dyn BackendPlugin, Handle) -> Result<()>,
    ) -> c_int {
        let handle = Handle(h);
        let mut guard = PLUGIN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(registered) = guard.as_mut() else {
            return -1;
        };

        let outcome =
            panic::catch_unwind(AssertUnwindSafe(|| f(registered.plugin.as_mut(), handle)));
        let message = match outcome {
            Ok(Ok(())) => return 0,
            Ok(Err(e)) => format!("{what}: {e}"),
            Err(payload) => format!("{what}: panic: {}", panic_message(&*payload)),
        };
        handle.error(&registered.name, &message);
        -1
    }

    unsafe extern "C" fn start(h: sys::clixon_handle) -> c_int {
        call(h, "start", |p, h| p.start(h))
    }

    unsafe extern "C" fn exit(h: sys::clixon_handle) -> c_int {
        call(h, "exit", |p, h| p.exit(h))
    }

    unsafe extern "C" fn reset(h: sys::clixon_handle, db: *const c_char) -> c_int {
        let db = unsafe { CStr::from_ptr(db) }.to_string_lossy().into_owned();
        call(h, "reset", |p, h| p.reset(h, &db))
    }

    unsafe extern "C" fn trans_begin(h: sys::clixon_handle, td: sys::transaction_data) -> c_int {
        call(h, "begin", |p, h| p.trans_begin(h, &Transaction(td)))
    }

    unsafe extern "C" fn trans_commit_done(
        h: sys::clixon_handle,
        td: sys::transaction_data,
    ) -> c_int {
        call(h, "commit done", |p, h| p.trans_commit_done(h, &Transaction(td)))
    }

    unsafe extern "C" fn trans_end(h: sys::clixon_handle, td: sys::transaction_data) -> c_int {
        call(h, "end", |p, h| p.trans_end(h, &Transaction(td)))
    }

    unsafe extern "C" fn trans_abort(h: sys::clixon_handle, td: sys::transaction_data) -> c_int {
        call(h, "abort", |p, h| p.trans_abort(h, &Transaction(td)))
    }

    /// Registered with clixon_event_reg_fd; the argument is the handle.
    pub(crate) unsafe extern "C" fn fd_event(fd: c_int, arg: *mut std::ffi::c_void) -> c_int {
        // An error is logged, not returned: -1 would end clixon's event
        // loop and with it the backend.
        let _ = call(arg, "event", |p, h| p.fd_event(h, fd));
        0
    }

    unsafe extern "C" fn trans_validate(h: sys::clixon_handle, td: sys::transaction_data) -> c_int {
        call(h, "validate", |p, h| p.trans_validate(h, &Transaction(td)))
    }

    unsafe extern "C" fn trans_commit(h: sys::clixon_handle, td: sys::transaction_data) -> c_int {
        call(h, "commit", |p, h| p.trans_commit(h, &Transaction(td)))
    }

    unsafe extern "C" fn trans_revert(h: sys::clixon_handle, td: sys::transaction_data) -> c_int {
        call(h, "revert", |p, h| p.trans_revert(h, &Transaction(td)))
    }

    /// Replies `<ok/>`, or an rpc-error for an [`RpcError`]. Only a panic,
    /// or clixon failing to write the reply, fails the callback.
    pub(crate) unsafe extern "C" fn rpc(
        h: sys::clixon_handle,
        xn: *mut sys::cxobj,
        cbret: *mut sys::cbuf,
        _arg: *mut std::ffi::c_void,
        regarg: *mut std::ffi::c_void,
    ) -> c_int {
        let handle = Handle(h);
        let name = unsafe { CStr::from_ptr(regarg.cast::<c_char>()) }.to_string_lossy();
        let mut guard = PLUGIN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(registered) = guard.as_mut() else {
            return -1;
        };

        let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
            registered.plugin.rpc(handle, &name, &RpcInput(xn))
        }));
        let rc = match outcome {
            Ok(Ok(())) => {
                let reply = c_string(&format!(
                    r#"<rpc-reply xmlns="{}"><ok/></rpc-reply>"#,
                    sys::NETCONF_BASE_NAMESPACE
                ));
                unsafe { sys::cbuf_append_str(cbret, reply.as_ptr()) }
            }
            Ok(Err(e)) => {
                let application = c"application".as_ptr();
                match e {
                    RpcError::InvalidValue(m) => unsafe {
                        sys::netconf_invalid_value(cbret, application, c_string(&m).as_ptr())
                    },
                    RpcError::AccessDenied(m) => unsafe {
                        sys::netconf_access_denied(cbret, application, c_string(&m).as_ptr())
                    },
                    RpcError::Failed(m) => unsafe {
                        sys::netconf_operation_failed(
                            cbret,
                            application,
                            c"%s".as_ptr(),
                            c_string(&m).as_ptr(),
                        )
                    },
                }
            }
            Err(payload) => {
                let message = format!("rpc {name}: panic: {}", panic_message(&*payload));
                handle.error(&registered.name, &message);
                return -1;
            }
        };
        if rc < 0 {
            -1
        } else {
            0
        }
    }

    /// Observes an RPC: writes no reply, so the next handler runs. A failing
    /// observer is logged and does not fail the RPC.
    unsafe extern "C" fn observe(
        h: sys::clixon_handle,
        xn: *mut sys::cxobj,
        _cbret: *mut sys::cbuf,
        _arg: *mut std::ffi::c_void,
        regarg: *mut std::ffi::c_void,
    ) -> c_int {
        let name = unsafe { CStr::from_ptr(regarg.cast::<c_char>()) }
            .to_string_lossy()
            .into_owned();
        let _ = call(h, "observe", |p, h| p.observe_rpc(h, &name, &RpcInput(xn)));
        0
    }

    unsafe extern "C" fn statedata(
        h: sys::clixon_handle,
        _nsc: *mut sys::cvec,
        xpath: *mut c_char,
        xconfig: *mut sys::cxobj,
    ) -> c_int {
        let xpath = (!xpath.is_null()).then(|| unsafe { CStr::from_ptr(xpath) }.to_string_lossy());
        call(h, "statedata", |p, h| {
            p.statedata(h, xpath.as_deref(), &mut StateTree(xconfig))
        })
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}

/// CString of `s`; interior NULs (which C cannot carry) become spaces.
fn c_string(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).expect("NULs were replaced")
}
