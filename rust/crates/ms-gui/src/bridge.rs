//! Native replacements for the Python-bridge modules the MiniScript IDE
//! imports via `pyimport`: `sys`, `os`, `subprocess`, `builtins`, `tempfile`.
//! They are registered in `Interp::native_modules`, which the `pyimport`
//! intrinsic already consults, so `ide.txt` runs unchanged.

use ms_core::error::{HostObj, MsErr, Res, Signal};
use ms_core::interp::Interp;
use ms_core::value::*;
use std::any::Any;
use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;

fn err<T>(e: MsErr) -> Result<T, Signal> {
    Err(Signal::Err(e))
}

fn str_arg(args: &[Value], i: usize) -> String {
    args.get(i).map(|v| v.display()).unwrap_or_default()
}

// Bound native method: a callable HostObj holding a closure.
pub struct BridgeFn {
    pub name: String,
    pub f: Box<dyn Fn(&mut Interp, Vec<Value>) -> Res>,
}

impl HostObj for BridgeFn {
    fn type_name(&self) -> &'static str {
        "function"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, _n: &str) -> Res {
        err(MsErr::key("methods have no members"))
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("methods have no members"))
    }
    fn call(&self, i: &mut Interp, args: Vec<Value>) -> Res {
        (self.f)(i, args)
    }
    fn display(&self) -> String {
        format!("<built-in function {}>", self.name)
    }
}

pub fn method(name: &str, f: impl Fn(&mut Interp, Vec<Value>) -> Res + 'static) -> Value {
    Value::Foreign(Rc::new(BridgeFn {
        name: name.to_string(),
        f: Box::new(f),
    }))
}

// ------------------------------------------------------------------- sys ----

pub struct SysModule {
    pub argv: Vec<String>,
    pub exe: String,
}

impl HostObj for SysModule {
    fn type_name(&self) -> &'static str {
        "module"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        match name {
            "argv" => Ok(Value::list(
                self.argv.iter().map(|a| Value::str(a.clone())).collect(),
            )),
            "executable" => Ok(Value::str(self.exe.clone())),
            "platform" => Ok(Value::str(std::env::consts::OS)),
            "version" => Ok(Value::str(format!(
                "MiniScript (msrun, rustc {})",
                rustc_version()
            ))),
            "maxsize" => Ok(Value::num(i64::MAX as f64)),
            _ => err(MsErr::key(format!("module 'sys' has no member '{}'", name))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("sys members are read-only"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("module 'sys' is not callable"))
    }
    fn display(&self) -> String {
        "<module sys>".to_string()
    }
}

fn rustc_version() -> String {
    match option_env!("RUSTC_VERSION") {
        Some(v) => v.to_string(),
        None => "unknown".to_string(),
    }
}

// -------------------------------------------------------------------- os ----

fn lex_abspath(p: &str) -> String {
    let path = Path::new(p);
    let abs: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(path),
            Err(_) => path.to_path_buf(),
        }
    };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out.to_string_lossy().to_string()
}

pub struct OsModule;

impl HostObj for OsModule {
    fn type_name(&self) -> &'static str {
        "module"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        match name {
            "getcwd" => Ok(method("os.getcwd", |_, _| {
                Ok(Value::str(
                    std::env::current_dir()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ))
            })),
            "chdir" => Ok(method("os.chdir", |_, a| {
                let d = str_arg(&a, 0);
                std::env::set_current_dir(&d).map_err(|e| {
                    Signal::Err(MsErr::new("E_IO", format!("chdir failed: {}", e)))
                })?;
                Ok(Value::Null)
            })),
            "getenv" => Ok(method("os.getenv", |_, a| {
                let k = str_arg(&a, 0);
                Ok(std::env::var(&k).map(Value::str).unwrap_or(Value::Null))
            })),
            "sep" => Ok(Value::str(std::path::MAIN_SEPARATOR.to_string())),
            "path" => Ok(Value::Foreign(Rc::new(OsPathModule))),
            _ => err(MsErr::key(format!("module 'os' has no member '{}'", name))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("os members are read-only"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("module 'os' is not callable"))
    }
    fn display(&self) -> String {
        "<module os>".to_string()
    }
}

pub struct OsPathModule;

impl HostObj for OsPathModule {
    fn type_name(&self) -> &'static str {
        "module"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        match name {
            "exists" => Ok(method("os.path.exists", |_, a| {
                let p = str_arg(&a, 0);
                Ok(Value::num(if Path::new(&p).exists() { 1.0 } else { 0.0 }))
            })),
            "abspath" => Ok(method("os.path.abspath", |_, a| {
                Ok(Value::str(lex_abspath(&str_arg(&a, 0))))
            })),
            "dirname" => Ok(method("os.path.dirname", |_, a| {
                let p = str_arg(&a, 0);
                let d = Path::new(&p)
                    .parent()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                Ok(Value::str(d))
            })),
            "basename" => Ok(method("os.path.basename", |_, a| {
                let p = str_arg(&a, 0);
                let b = Path::new(&p)
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| p.clone());
                Ok(Value::str(b))
            })),
            "join" => Ok(method("os.path.join", |_, a| {
                let mut out = PathBuf::new();
                for v in &a {
                    if !matches!(v, Value::Null) {
                        out.push(v.display());
                    }
                }
                Ok(Value::str(out.to_string_lossy().to_string()))
            })),
            "isdir" => Ok(method("os.path.isdir", |_, a| {
                let p = str_arg(&a, 0);
                Ok(Value::num(
                    if Path::new(&p).is_dir() { 1.0 } else { 0.0 },
                ))
            })),
            "isfile" => Ok(method("os.path.isfile", |_, a| {
                let p = str_arg(&a, 0);
                Ok(Value::num(
                    if Path::new(&p).is_file() { 1.0 } else { 0.0 },
                ))
            })),
            _ => err(MsErr::key(format!(
                "module 'os.path' has no member '{}'",
                name
            ))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("os.path members are read-only"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("module 'os.path' is not callable"))
    }
    fn display(&self) -> String {
        "<module os.path>".to_string()
    }
}

// --------------------------------------------------------------- builtins ---

pub struct FileObj {
    pub path: String,
    pub file: Rc<RefCell<Option<std::fs::File>>>,
}

impl HostObj for FileObj {
    fn type_name(&self) -> &'static str {
        "file"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        let file = self.file.clone();
        match name {
            "read" => Ok(method("file.read", move |_, _| {
                let mut f = file.borrow_mut();
                if let Some(f) = f.as_mut() {
                    let mut s = String::new();
                    match f.read_to_string(&mut s) {
                        Ok(_) => Ok(Value::str(s)),
                        Err(e) => err(MsErr::new("E_IO", format!("read failed: {}", e))),
                    }
                } else {
                    err(MsErr::new("E_IO", "read of closed file"))
                }
            })),
            "write" => Ok(method("file.write", move |_, a| {
                let s = str_arg(&a, 0);
                let mut f = file.borrow_mut();
                if let Some(f) = f.as_mut() {
                    match f.write_all(s.as_bytes()) {
                        Ok(()) => Ok(Value::num(s.len() as f64)),
                        Err(e) => err(MsErr::new("E_IO", format!("write failed: {}", e))),
                    }
                } else {
                    err(MsErr::new("E_IO", "write to closed file"))
                }
            })),
            "seek" => Ok(method("file.seek", move |_, a| {
                let pos = a.first().map(|v| v.as_num()).unwrap_or(0.0) as u64;
                let mut f = file.borrow_mut();
                if let Some(f) = f.as_mut() {
                    match f.seek(SeekFrom::Start(pos)) {
                        Ok(_) => Ok(Value::num(pos as f64)),
                        Err(e) => err(MsErr::new("E_IO", format!("seek failed: {}", e))),
                    }
                } else {
                    err(MsErr::new("E_IO", "seek on closed file"))
                }
            })),
            "close" => Ok(method("file.close", move |_, _| {
                *file.borrow_mut() = None;
                Ok(Value::Null)
            })),
            "flush" => Ok(method("file.flush", move |_, _| {
                if let Some(f) = file.borrow_mut().as_mut() {
                    let _ = f.flush();
                }
                Ok(Value::Null)
            })),
            _ => err(MsErr::key(format!("file has no member '{}'", name))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("file members are methods"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("file object is not callable"))
    }
    fn display(&self) -> String {
        format!("<file {}>", self.path)
    }
}

pub struct BuiltinsModule;

impl HostObj for BuiltinsModule {
    fn type_name(&self) -> &'static str {
        "module"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        match name {
            "open" => Ok(method("open", |_, a| {
                let path = str_arg(&a, 0);
                let mode = str_arg(&a, 1);
                let write = mode.contains('w') || mode.contains('+');
                let append = mode.contains('a');
                let res = if write {
                    if append {
                        std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&path)
                    } else {
                        std::fs::OpenOptions::new()
                            .create(true)
                            .write(true)
                            .truncate(true)
                            .open(&path)
                    }
                } else {
                    std::fs::File::open(&path)
                };
                match res {
                    Ok(f) => Ok(Value::Foreign(Rc::new(FileObj {
                        path,
                        file: Rc::new(RefCell::new(Some(f))),
                    }))),
                    Err(e) => err(MsErr::new("E_IO", format!("open '{}' failed: {}", path, e))),
                }
            })),
            "gettempdir" => Ok(method("gettempdir", |_, _| {
                Ok(Value::str(env_tempdir()))
            })),
            _ => err(MsErr::key(format!(
                "module 'builtins' has no member '{}'",
                name
            ))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("builtins members are read-only"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("module 'builtins' is not callable"))
    }
    fn display(&self) -> String {
        "<module builtins>".to_string()
    }
}

fn env_tempdir() -> String {
    std::env::temp_dir().to_string_lossy().to_string()
}

// ------------------------------------------------------------- subprocess ---

pub struct PopenObj {
    pub child: Rc<RefCell<Option<Child>>>,
}

impl HostObj for PopenObj {
    fn type_name(&self) -> &'static str {
        "popen"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        let child = self.child.clone();
        match name {
            "poll" => Ok(method("popen.poll", move |_, _| {
                let mut c = child.borrow_mut();
                match c.as_mut() {
                    None => Ok(Value::Null),
                    Some(c) => match c.try_wait() {
                        Ok(Some(status)) => {
                            Ok(Value::num(status.code().unwrap_or(-1) as f64))
                        }
                        Ok(None) => Ok(Value::Null),
                        Err(e) => err(MsErr::new("E_IO", format!("poll failed: {}", e))),
                    },
                }
            })),
            "wait" => Ok(method("popen.wait", move |_, _| {
                let mut c = child.borrow_mut();
                match c.as_mut() {
                    None => Ok(Value::Null),
                    Some(c) => match c.wait() {
                        Ok(status) => Ok(Value::num(status.code().unwrap_or(-1) as f64)),
                        Err(e) => err(MsErr::new("E_IO", format!("wait failed: {}", e))),
                    },
                }
            })),
            "kill" => Ok(method("popen.kill", move |_, _| {
                if let Some(c) = child.borrow_mut().as_mut() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                Ok(Value::Null)
            })),
            "pid" => Ok(Value::num(
                child
                    .borrow()
                    .as_ref()
                    .map(|c| c.id() as f64)
                    .unwrap_or(0.0),
            )),
            _ => err(MsErr::key(format!("popen has no member '{}'", name))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("popen members are methods"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("popen object is not callable"))
    }
    fn display(&self) -> String {
        "<subprocess.Popen>".to_string()
    }
}

pub struct SubprocessModule;

impl HostObj for SubprocessModule {
    fn type_name(&self) -> &'static str {
        "module"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        match name {
            "Popen" => Ok(method("subprocess.Popen", |_, a| {
                let cmd: Vec<String> = match a.first() {
                    Some(Value::List(l)) => l
                        .borrow()
                        .iter()
                        .map(|v| v.display())
                        .collect(),
                    Some(v) => vec![v.display()],
                    None => return err(MsErr::ty("Popen: command list required")),
                };
                if cmd.is_empty() {
                    return err(MsErr::ty("Popen: empty command"));
                }
                // Positional args mirror CPython: (cmd, bufsize, executable,
                // stdin, stdout, stderr).  stdout/stderr may be file handles
                // (used by the IDE's run log); anything else is inherited.
                let stdio_of = |v: Option<&Value>| -> Stdio {
                    match v {
                        Some(Value::Foreign(h)) => {
                            if let Some(fh) = h.as_any().downcast_ref::<FileObj>() {
                                if let Ok(f) = std::fs::OpenOptions::new()
                                    .create(true)
                                    .write(true)
                                    .truncate(true)
                                    .open(&fh.path)
                                {
                                    return Stdio::from(f);
                                }
                            }
                            Stdio::null()
                        }
                        _ => Stdio::null(),
                    }
                };
                let stdout = stdio_of(a.get(4));
                let stderr = stdio_of(a.get(5));
                let child = Command::new(&cmd[0])
                    .args(&cmd[1..])
                    .stdin(Stdio::null())
                    .stdout(stdout)
                    .stderr(stderr)
                    .spawn();
                match child {
                    Ok(c) => Ok(Value::Foreign(Rc::new(PopenObj {
                        child: Rc::new(RefCell::new(Some(c))),
                    }))),
                    Err(e) => err(MsErr::new(
                        "E_IO",
                        format!("Popen '{}' failed: {}", cmd[0], e),
                    )),
                }
            })),
            "run" => Ok(method("subprocess.run", |_, a| {
                let cmd: Vec<String> = match a.first() {
                    Some(Value::List(l)) => l.borrow().iter().map(|v| v.display()).collect(),
                    Some(v) => vec![v.display()],
                    None => return err(MsErr::ty("run: command list required")),
                };
                if cmd.is_empty() {
                    return err(MsErr::ty("run: empty command"));
                }
                match Command::new(&cmd[0]).args(&cmd[1..]).status() {
                    Ok(st) => Ok(Value::num(st.code().unwrap_or(-1) as f64)),
                    Err(e) => err(MsErr::new(
                        "E_IO",
                        format!("run '{}' failed: {}", cmd[0], e),
                    )),
                }
            })),
            _ => err(MsErr::key(format!(
                "module 'subprocess' has no member '{}'",
                name
            ))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("subprocess members are read-only"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("module 'subprocess' is not callable"))
    }
    fn display(&self) -> String {
        "<module subprocess>".to_string()
    }
}

// -------------------------------------------------------------- tempfile ----

pub struct TempfileModule;

impl HostObj for TempfileModule {
    fn type_name(&self) -> &'static str {
        "module"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        match name {
            "gettempdir" => Ok(method("tempfile.gettempdir", |_, _| {
                Ok(Value::str(env_tempdir()))
            })),
            _ => err(MsErr::key(format!(
                "module 'tempfile' has no member '{}'",
                name
            ))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("tempfile members are read-only"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("module 'tempfile' is not callable"))
    }
    fn display(&self) -> String {
        "<module tempfile>".to_string()
    }
}

// ---------------------------------------------------------------- install ---

/// Register the native Python-bridge stand-ins: `sys`, `os`, `subprocess`,
/// `builtins`, `tempfile`.  `argv` mirrors CPython's `sys.argv`:
/// `[interpreter, script, extra args...]`.
pub fn install(interp: &mut Interp, argv: Vec<String>) {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| argv.first().cloned().unwrap_or_default());
    interp
        .native_modules
        .insert("sys".to_string(), Value::Foreign(Rc::new(SysModule { argv, exe })));
    interp
        .native_modules
        .insert("os".to_string(), Value::Foreign(Rc::new(OsModule)));
    interp
        .native_modules
        .insert("subprocess".to_string(), Value::Foreign(Rc::new(SubprocessModule)));
    interp
        .native_modules
        .insert("builtins".to_string(), Value::Foreign(Rc::new(BuiltinsModule)));
    interp
        .native_modules
        .insert("tempfile".to_string(), Value::Foreign(Rc::new(TempfileModule)));
}
