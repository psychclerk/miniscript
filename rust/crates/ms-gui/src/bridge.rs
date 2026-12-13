//! Native replacements for the Python-bridge modules the MiniScript IDE
//! imports via `pyimport`: `sys`, `os`, `subprocess`, `builtins`, `tempfile`.
//! They are registered in `Interp::native_modules`, which the `pyimport`
//! intrinsic already consults, so `ide.txt` runs unchanged.

use ms_core::error::{HostObj, MsErr, Res, Signal};
use ms_core::format::type_name;
use ms_core::interp::Interp;
use ms_core::value::*;
use std::any::Any;
use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn err<T>(e: MsErr) -> Result<T, Signal> {
    Err(Signal::Err(e))
}

fn str_arg(args: &[Value], i: usize) -> String {
    args.get(i).map(|v| v.display()).unwrap_or_default()
}

fn num_arg(args: &[Value], i: usize, what: &str) -> Result<f64, Signal> {
    match args.get(i) {
        Some(v) if v.is_num() => Ok(v.as_num()),
        Some(v) => err(MsErr::ty(format!(
            "{}: expected a number, got {}",
            what,
            type_name(v)
        ))),
        None => err(MsErr::ty(format!("{}: missing argument", what))),
    }
}

fn list_arg(args: &[Value], i: usize, what: &str) -> Result<Rc<RefCell<Vec<Value>>>, Signal> {
    match args.get(i) {
        Some(Value::List(l)) => Ok(l.clone()),
        Some(v) => err(MsErr::ty(format!(
            "{}: expected a list, got {}",
            what,
            type_name(v)
        ))),
        None => err(MsErr::ty(format!("{}: missing argument", what))),
    }
}

fn math_domain(name: &str) -> Signal {
    Signal::Err(MsErr::new("E_MATH", format!("{}: math domain error", name)))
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
            "sum" => Ok(method("sum", |_, a| {
                let l = list_arg(&a, 0, "sum")?;
                let mut total = if a.len() > 1 { a[1].as_num() } else { 0.0 };
                for v in l.borrow().iter() {
                    if !v.is_num() {
                        return err(MsErr::ty(format!(
                            "sum: expected numbers, got {}",
                            type_name(v)
                        )));
                    }
                    total += v.as_num();
                }
                Ok(Value::num(total))
            })),
            "min" => Ok(method("min", |_, a| minmax(&a, false))),
            "max" => Ok(method("max", |_, a| minmax(&a, true))),
            "abs" => Ok(method("abs", |_, a| {
                let x = num_arg(&a, 0, "abs")?;
                Ok(Value::num(x.abs()))
            })),
            "pow" => Ok(method("pow", |_, a| {
                let x = num_arg(&a, 0, "pow")?;
                let y = num_arg(&a, 1, "pow")?;
                Ok(Value::num(x.powf(y)))
            })),
            "round" => Ok(method("round", |_, a| {
                let x = num_arg(&a, 0, "round")?;
                if a.len() > 1 {
                    let d = num_arg(&a, 1, "round")?;
                    let f = 10f64.powf(d);
                    Ok(Value::num((x * f).round() / f))
                } else {
                    Ok(Value::num(x.round()))
                }
            })),
            "len" => Ok(method("len", |_, a| match a.first() {
                Some(Value::Str(s)) => Ok(Value::num(s.chars().count() as f64)),
                Some(Value::List(l)) => Ok(Value::num(l.borrow().len() as f64)),
                Some(Value::Map(m)) => Ok(Value::num(m.borrow().len() as f64)),
                Some(v) => err(MsErr::ty(format!(
                    "len: object of type '{}' has no len()",
                    type_name(v)
                ))),
                None => err(MsErr::ty("len: missing argument")),
            })),
            "ord" => Ok(method("ord", |_, a| {
                let s = str_arg(&a, 0);
                match s.chars().next() {
                    Some(c) => Ok(Value::num(c as u32 as f64)),
                    None => err(MsErr::new("E_PARAM", "ord: empty string")),
                }
            })),
            "chr" => Ok(method("chr", |_, a| {
                let n = num_arg(&a, 0, "chr")?;
                match char::from_u32(n as u32) {
                    Some(c) => Ok(Value::str(c.to_string())),
                    None => err(MsErr::new("E_PARAM", "chr: code out of range")),
                }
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

// ------------------------------------------------------------------ time ----

pub struct TimeModule;

impl HostObj for TimeModule {
    fn type_name(&self) -> &'static str {
        "module"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        match name {
            "monotonic" | "perf_counter" => {
                let n = name.to_string();
                Ok(method(&n, move |_, _| {
                    static START: OnceLock<Instant> = OnceLock::new();
                    let start = START.get_or_init(Instant::now);
                    Ok(Value::num(start.elapsed().as_secs_f64()))
                }))
            }
            "time" => Ok(method("time", |_, _| {
                let secs = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs_f64())
                    .unwrap_or(0.0);
                Ok(Value::num(secs))
            })),
            "sleep" => Ok(method("sleep", |_, a| {
                let secs = num_arg(&a, 0, "sleep")?;
                if secs > 0.0 {
                    std::thread::sleep(Duration::from_secs_f64(secs));
                }
                Ok(Value::Null)
            })),
            _ => err(MsErr::key(format!("module 'time' has no member '{}'", name))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("time members are read-only"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("module 'time' is not callable"))
    }
    fn display(&self) -> String {
        "<module time>".to_string()
    }
}

// ------------------------------------------------------------------ math ----

fn math_fn1(name: &str, f: fn(f64) -> f64) -> Value {
    let n = name.to_string();
    method(name, move |_, a| {
        let x = num_arg(&a, 0, &n)?;
        let r = f(x);
        if r.is_nan() {
            return Err(math_domain(&n));
        }
        Ok(Value::num(r))
    })
}

fn math_fn2(name: &str, f: fn(f64, f64) -> f64) -> Value {
    let n = name.to_string();
    method(name, move |_, a| {
        let x = num_arg(&a, 0, &n)?;
        let y = num_arg(&a, 1, &n)?;
        let r = f(x, y);
        if r.is_nan() {
            return Err(math_domain(&n));
        }
        Ok(Value::num(r))
    })
}

pub struct MathModule;

impl HostObj for MathModule {
    fn type_name(&self) -> &'static str {
        "module"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn get_member(&self, _i: &mut Interp, name: &str) -> Res {
        match name {
            "pi" => Ok(Value::num(std::f64::consts::PI)),
            "tau" => Ok(Value::num(std::f64::consts::TAU)),
            "e" => Ok(Value::num(std::f64::consts::E)),
            "inf" => Ok(Value::num(f64::INFINITY)),
            "sin" => Ok(math_fn1("sin", f64::sin)),
            "cos" => Ok(math_fn1("cos", f64::cos)),
            "tan" => Ok(math_fn1("tan", f64::tan)),
            "asin" => Ok(math_fn1("asin", f64::asin)),
            "acos" => Ok(math_fn1("acos", f64::acos)),
            "atan" => Ok(math_fn1("atan", f64::atan)),
            "sqrt" => Ok(math_fn1("sqrt", f64::sqrt)),
            "floor" => Ok(math_fn1("floor", f64::floor)),
            "ceil" => Ok(math_fn1("ceil", f64::ceil)),
            "exp" => Ok(math_fn1("exp", f64::exp)),
            "log10" => Ok(math_fn1("log10", f64::log10)),
            "log2" => Ok(math_fn1("log2", f64::log2)),
            "abs" => Ok(math_fn1("abs", f64::abs)),
            "sinh" => Ok(math_fn1("sinh", f64::sinh)),
            "cosh" => Ok(math_fn1("cosh", f64::cosh)),
            "tanh" => Ok(math_fn1("tanh", f64::tanh)),
            "atan2" => Ok(math_fn2("atan2", f64::atan2)),
            "pow" => Ok(math_fn2("pow", f64::powf)),
            "hypot" => Ok(math_fn2("hypot", f64::hypot)),
            "log" => Ok(method("log", |_, a| {
                let x = num_arg(&a, 0, "log")?;
                if x <= 0.0 {
                    return Err(math_domain("log"));
                }
                let v = if a.len() > 1 {
                    let b = num_arg(&a, 1, "log")?;
                    x.ln() / b.ln()
                } else {
                    x.ln()
                };
                Ok(Value::num(v))
            })),
            "round" => Ok(method("round", |_, a| {
                let x = num_arg(&a, 0, "round")?;
                if a.len() > 1 {
                    let d = num_arg(&a, 1, "round")?;
                    let f = 10f64.powf(d);
                    Ok(Value::num((x * f).round() / f))
                } else {
                    Ok(Value::num(x.round()))
                }
            })),
            _ => err(MsErr::key(format!("module 'math' has no member '{}'", name))),
        }
    }
    fn set_member(&self, _i: &mut Interp, _n: &str, _v: Value) -> Result<(), Signal> {
        err(MsErr::key("math members are read-only"))
    }
    fn call(&self, _i: &mut Interp, _a: Vec<Value>) -> Res {
        err(MsErr::ty("module 'math' is not callable"))
    }
    fn display(&self) -> String {
        "<module math>".to_string()
    }
}

fn minmax(args: &[Value], want_max: bool) -> Res {
    let items: Vec<Value> = if args.len() == 1 {
        match &args[0] {
            Value::List(l) => l.borrow().clone(),
            v => vec![v.clone()],
        }
    } else {
        args.to_vec()
    };
    if items.is_empty() {
        return err(MsErr::new("E_PARAM", "min/max: empty sequence"));
    }
    let mut best: Option<Value> = None;
    for v in items {
        if !v.is_num() {
            return err(MsErr::ty(format!(
                "min/max: expected numbers, got {}",
                type_name(&v)
            )));
        }
        best = Some(match best {
            None => v,
            Some(b) => {
                let bv = b.as_num();
                let vv = v.as_num();
                if (want_max && vv > bv) || (!want_max && vv < bv) {
                    v
                } else {
                    b
                }
            }
        });
    }
    Ok(best.unwrap())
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
    interp
        .native_modules
        .insert("time".to_string(), Value::Foreign(Rc::new(TimeModule)));
    interp
        .native_modules
        .insert("math".to_string(), Value::Foreign(Rc::new(MathModule)));
}
