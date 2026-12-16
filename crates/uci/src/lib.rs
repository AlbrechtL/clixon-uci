//! libuci as a [`UciStore`], through the C shim in `shim.c`.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};

use uci_model::diff::Op;
use uci_model::store::UciStore;
use uci_model::{valid_package_name, Error, Package, Result, Section, Value};

#[repr(C)]
struct UciContext {
    _private: [u8; 0],
}

type VisitFn = unsafe extern "C" fn(
    arg: *mut c_void,
    kind: c_int,
    a: *const c_char,
    b: *const c_char,
    anonymous: c_int,
);

const CU_SECTION: c_int = 0;
const CU_OPTION: c_int = 1;
const CU_LIST: c_int = 2;
const CU_LIST_VALUE: c_int = 3;

extern "C" {
    fn cu_open(confdir: *const c_char, savedir: *const c_char) -> *mut UciContext;
    fn cu_close(ctx: *mut UciContext);
    fn cu_error(ctx: *mut UciContext) -> *const c_char;
    fn cu_read(
        ctx: *mut UciContext,
        package: *const c_char,
        visit: VisitFn,
        arg: *mut c_void,
    ) -> c_int;
    fn cu_begin(ctx: *mut UciContext, package: *const c_char) -> c_int;
    fn cu_set(
        ctx: *mut UciContext,
        package: *const c_char,
        section: *const c_char,
        option: *const c_char,
        value: *const c_char,
    ) -> c_int;
    fn cu_add_list(
        ctx: *mut UciContext,
        package: *const c_char,
        section: *const c_char,
        option: *const c_char,
        value: *const c_char,
    ) -> c_int;
    fn cu_delete(
        ctx: *mut UciContext,
        package: *const c_char,
        section: *const c_char,
        option: *const c_char,
    ) -> c_int;
    fn cu_rename(
        ctx: *mut UciContext,
        package: *const c_char,
        section: *const c_char,
        new_name: *const c_char,
    ) -> c_int;
    fn cu_reorder(
        ctx: *mut UciContext,
        package: *const c_char,
        section: *const c_char,
        pos: c_int,
    ) -> c_int;
    fn cu_commit(ctx: *mut UciContext, package: *const c_char) -> c_int;
    fn cu_abort(ctx: *mut UciContext, package: *const c_char);
}

/// UCI configuration in `confdir` (normally /etc/config), with deltas kept in
/// a private `savedir`. Changes staged by others in /tmp/.uci are neither
/// seen nor committed.
pub struct Libuci {
    ctx: *mut UciContext,
    confdir: PathBuf,
}

// clixon_backend is single-threaded; the context is only ever used from
// the thread that runs the plugin's callbacks.
unsafe impl Send for Libuci {}

fn cstr(s: &str) -> Result<CString> {
    CString::new(s).map_err(|_| Error(format!("'{}' contains a NUL", s.escape_debug())))
}

impl Libuci {
    /// Opens a context. `savedir` is created, and emptied: deltas left there
    /// by a backend that died mid-commit must not be committed later.
    pub fn open(confdir: &Path, savedir: &Path) -> Result<Self> {
        std::fs::create_dir_all(savedir)
            .map_err(|e| Error(format!("{}: {e}", savedir.display())))?;
        if let Ok(entries) = std::fs::read_dir(savedir) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let c = cstr(&confdir.to_string_lossy())?;
        let s = cstr(&savedir.to_string_lossy())?;
        let ctx = unsafe { cu_open(c.as_ptr(), s.as_ptr()) };
        if ctx.is_null() {
            return Err(Error::msg("cannot allocate a UCI context"));
        }
        Ok(Libuci {
            ctx,
            confdir: confdir.to_path_buf(),
        })
    }

    pub fn confdir(&self) -> &Path {
        &self.confdir
    }

    fn check(&self, rc: c_int, what: &str) -> Result<()> {
        if rc == 0 {
            return Ok(());
        }
        let message = unsafe { CStr::from_ptr(cu_error(self.ctx)) }.to_string_lossy();
        Err(Error(format!("{what}: {message}")))
    }

    fn apply_one(&mut self, p: &CStr, package: &str, op: &Op) -> Result<()> {
        let null = std::ptr::null();
        match op {
            Op::AddSection { name, stype } | Op::SetType { name, stype } => {
                let (n, t) = (cstr(name)?, cstr(stype)?);
                let rc = unsafe { cu_set(self.ctx, p.as_ptr(), n.as_ptr(), null, t.as_ptr()) };
                self.check(rc, &format!("set {package}.{name}={stype}"))
            }
            Op::DeleteSection { name } => {
                let n = cstr(name)?;
                let rc = unsafe { cu_delete(self.ctx, p.as_ptr(), n.as_ptr(), null) };
                self.check(rc, &format!("delete {package}.{name}"))
            }
            Op::SetOption {
                section,
                option,
                value,
            } => {
                let (s, o, v) = (cstr(section)?, cstr(option)?, cstr(value)?);
                let rc =
                    unsafe { cu_set(self.ctx, p.as_ptr(), s.as_ptr(), o.as_ptr(), v.as_ptr()) };
                self.check(rc, &format!("set {package}.{section}.{option}"))
            }
            Op::SetList {
                section,
                option,
                values,
            } => {
                let (s, o) = (cstr(section)?, cstr(option)?);
                let rc = unsafe { cu_delete(self.ctx, p.as_ptr(), s.as_ptr(), o.as_ptr()) };
                self.check(rc, &format!("delete {package}.{section}.{option}"))?;
                for value in values {
                    let v = cstr(value)?;
                    let rc = unsafe {
                        cu_add_list(self.ctx, p.as_ptr(), s.as_ptr(), o.as_ptr(), v.as_ptr())
                    };
                    self.check(rc, &format!("add_list {package}.{section}.{option}"))?;
                }
                Ok(())
            }
            Op::DeleteOption { section, option } => {
                let (s, o) = (cstr(section)?, cstr(option)?);
                let rc = unsafe { cu_delete(self.ctx, p.as_ptr(), s.as_ptr(), o.as_ptr()) };
                self.check(rc, &format!("delete {package}.{section}.{option}"))
            }
            Op::Reorder { section, pos } => {
                let s = cstr(section)?;
                let pos = c_int::try_from(*pos).map_err(Error::msg)?;
                let rc = unsafe { cu_reorder(self.ctx, p.as_ptr(), s.as_ptr(), pos) };
                self.check(rc, &format!("reorder {package}.{section}"))
            }
            Op::Rename { section, new_name } => {
                let (s, n) = (cstr(section)?, cstr(new_name)?);
                let rc = unsafe { cu_rename(self.ctx, p.as_ptr(), s.as_ptr(), n.as_ptr()) };
                self.check(rc, &format!("rename {package}.{section}={new_name}"))
            }
        }
    }
}

impl Drop for Libuci {
    fn drop(&mut self) {
        unsafe { cu_close(self.ctx) }
    }
}

/// Collects what cu_read reports.
struct Reader {
    package: Package,
}

unsafe extern "C" fn visit(
    arg: *mut c_void,
    kind: c_int,
    a: *const c_char,
    b: *const c_char,
    anonymous: c_int,
) {
    let reader = unsafe { &mut *arg.cast::<Reader>() };
    let text = |p: *const c_char| {
        if p.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    };
    let sections = &mut reader.package.sections;
    match kind {
        CU_SECTION => {
            let mut s = Section::new(&text(a), &text(b));
            s.anonymous = anonymous != 0;
            sections.push(s);
        }
        CU_OPTION => {
            if let Some(s) = sections.last_mut() {
                s.options.push((text(a), Value::Option(text(b))));
            }
        }
        CU_LIST => {
            if let Some(s) = sections.last_mut() {
                s.options.push((text(a), Value::List(Vec::new())));
            }
        }
        CU_LIST_VALUE => {
            if let Some((_, Value::List(values))) =
                sections.last_mut().and_then(|s| s.options.last_mut())
            {
                values.push(text(b));
            }
        }
        _ => {}
    }
}

impl UciStore for Libuci {
    fn packages(&mut self) -> Result<Vec<String>> {
        let entries = std::fs::read_dir(&self.confdir)
            .map_err(|e| Error(format!("{}: {e}", self.confdir.display())))?;
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| valid_package_name(n))
            .collect();
        names.sort();
        Ok(names)
    }

    fn load(&mut self, package: &str) -> Result<Package> {
        let p = cstr(package)?;
        let mut reader = Reader {
            package: Package::new(package),
        };
        let rc = unsafe {
            cu_read(
                self.ctx,
                p.as_ptr(),
                visit,
                (&mut reader as *mut Reader).cast(),
            )
        };
        self.check(rc, &format!("load {package}"))?;
        Ok(reader.package)
    }

    fn apply(&mut self, package: &str, ops: &[Op]) -> Result<()> {
        if ops.is_empty() {
            return Ok(());
        }
        let p = cstr(package)?;
        let rc = unsafe { cu_begin(self.ctx, p.as_ptr()) };
        self.check(rc, &format!("load {package}"))?;
        for op in ops {
            if let Err(e) = self.apply_one(&p, package, op) {
                unsafe { cu_abort(self.ctx, p.as_ptr()) };
                return Err(e);
            }
        }
        let rc = unsafe { cu_commit(self.ctx, p.as_ptr()) };
        if rc != 0 {
            let e = self.check(rc, &format!("commit {package}"));
            unsafe { cu_abort(self.ctx, p.as_ptr()) };
            return e;
        }
        Ok(())
    }
}
