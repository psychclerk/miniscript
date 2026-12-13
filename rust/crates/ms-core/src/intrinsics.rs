#![allow(non_snake_case)]

//! Builtin intrinsics, ported from the Python runtime prelude.  Self-style
//! intrinsics take the receiver as their first argument (either via member
//! auto-invoke, `x.len`, or as a plain first argument, `len(x)`).

use crate::error::{err, Intrinsic, Res, Signal};
use crate::interp::Interp;
use crate::value::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

type IntrFn = fn(&mut Interp, Value, Vec<Value>) -> Res;

const fn intr(name: &'static str, params: &'static [&'static str], selfstyle: bool, f: IntrFn) -> Intrinsic {
    Intrinsic { name, params, selfstyle, f }
}

thread_local! {
    static REGISTRY: RefCell<HashMap<&'static str, Rc<Intrinsic>>> =
        RefCell::new(HashMap::new());
}

pub fn install(interp: &mut Interp) {
    REGISTRY.with(|r| {
        let mut r = r.borrow_mut();
        r.clear();
        for i in all() {
            r.insert(i.name, Rc::new(i.clone()));
        }
    });
    REGISTRY.with(|r| {
        for (name, i) in r.borrow().iter() {
            interp.globals.set_local(name, Value::Intrinsic(i.clone()));
        }
    });
    let color = get_many(&[
        "reset", "bold", "dim", "underline", "blink", "reverse", "hidden",
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
        "bgBlack", "bgRed", "bgGreen", "bgYellow", "bgBlue", "bgMagenta", "bgCyan", "bgWhite",
        "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue",
        "brightMagenta", "brightCyan", "brightWhite",
        "bgBrightBlack", "bgBrightRed", "bgBrightGreen", "bgBrightYellow", "bgBrightBlue",
        "bgBrightMagenta", "bgBrightCyan", "bgBrightWhite",
        "fg256", "bg256", "fgRgb", "bgRgb",
    ]);
    interp.globals.set_local("color", color);
}

fn get_many(names: &[&str]) -> Value {
    let mut m = crate::value::MapT::new();
    for n in names {
        let mut reg_name = String::from("color");
        let mut ch = n.chars();
        if let Some(c) = ch.next() {
            reg_name.extend(c.to_uppercase());
            reg_name.push_str(ch.as_str());
        }
        if let Some(i) = by_name(&reg_name) {
            m.insert(Value::str(*n), Value::Intrinsic(i));
        }
    }
    Value::map(m)
}

pub fn by_name(name: &str) -> Option<Rc<Intrinsic>> {
    REGISTRY.with(|r| r.borrow().get(name).cloned())
}

pub fn string_method(name: &str) -> Option<Rc<Intrinsic>> {
    const M: &[&str] = &[
        "len", "upper", "lower", "val", "code", "indexOf", "insert", "remove",
        "replace", "split", "hasIndex", "slice", "indexes", "values",
    ];
    if M.contains(&name) {
        by_name(name)
    } else {
        None
    }
}

pub fn list_method(name: &str) -> Option<Rc<Intrinsic>> {
    const M: &[&str] = &[
        "len", "upper", "lower", "indexes", "values", "hasIndex", "indexOf",
        "insert", "push", "pop", "pull", "remove", "replace", "sum", "sort",
        "shuffle", "join", "split", "slice",
    ];
    if M.contains(&name) {
        by_name(name)
    } else {
        None
    }
}

pub fn map_method(name: &str) -> Option<Rc<Intrinsic>> {
    const M: &[&str] = &[
        "len", "indexes", "values", "hasIndex", "indexOf", "insert", "push",
        "pop", "pull", "remove", "replace",
    ];
    if M.contains(&name) {
        by_name(name)
    } else {
        None
    }
}

// ---- helpers ----

fn arg0(selfv: &Value, args: &[Value]) -> Value {
    if !matches!(selfv, Value::Null) {
        selfv.clone()
    } else {
        args.first().cloned().unwrap_or(Value::Null)
    }
}

fn num_arg(selfv: &Value, args: &[Value], i: usize) -> f64 {
    if !matches!(selfv, Value::Null) {
        return selfv.as_num();
    }
    args.get(i).map(|v| v.as_num()).unwrap_or(0.0)
}

fn want_num(v: &Value, ctx: &str) -> Result<f64, Signal> {
    match v {
        Value::Num(n) => Ok(*n),
        Value::Null => Ok(0.0),
        v => err(crate::error::MsErr::ty(format!(
            "Type Error: expected a number in {}, got {}",
            ctx,
            crate::format::type_name(v)
        ))),
    }
}

fn chars_of(s: &str) -> Vec<char> {
    s.chars().collect()
}

// ---- math ----

fn f_abs(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res { let _ = i; Ok(Value::Num(num_arg(&sv, &a, 0).abs())) }
fn f_acos(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res { let _ = i; Ok(Value::Num(num_arg(&sv, &a, 0).acos())) }
fn f_asin(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res { let _ = i; Ok(Value::Num(num_arg(&sv, &a, 0).asin())) }
fn f_atan(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let y = num_arg(&sv, &a, 0);
    if matches!(sv, Value::Null) {
        if let Some(x) = a.get(1) {
            return Ok(Value::Num(y.atan2(x.as_num())));
        }
    }
    Ok(Value::Num(y.atan()))
}
fn f_atan2(_i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = sv;
    let y = want_num(a.get(0).unwrap_or(&Value::Null), "atan2")?;
    let x = want_num(a.get(1).unwrap_or(&Value::Null), "atan2")?;
    Ok(Value::Num(y.atan2(x)))
}
fn f_ceil(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res { let _ = i; Ok(Value::Num(num_arg(&sv, &a, 0).ceil())) }
fn f_cos(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res { let _ = i; Ok(Value::Num(num_arg(&sv, &a, 0).cos())) }
fn f_floor(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res { let _ = i; Ok(Value::Num(num_arg(&sv, &a, 0).floor())) }
fn f_sin(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res { let _ = i; Ok(Value::Num(num_arg(&sv, &a, 0).sin())) }
fn f_sqrt(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res { let _ = i; Ok(Value::Num(num_arg(&sv, &a, 0).sqrt())) }
fn f_tan(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res { let _ = i; Ok(Value::Num(num_arg(&sv, &a, 0).tan())) }

fn f_round(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let x = num_arg(&sv, &a, 0);
    let has_d = a
        .get(1)
        .map(|v| !matches!(v, Value::Null))
        .unwrap_or(false);
    if !has_d {
        let f = x.floor();
        let diff = x - f;
        let r = if diff > 0.5 {
            f + 1.0
        } else if diff < 0.5 {
            f
        } else if (f as i64) % 2 == 0 {
            f
        } else {
            f + 1.0
        };
        return Ok(Value::Num(r));
    }
    let d = a.get(1).unwrap().as_num() as i32;
    if d == 0 {
        let f = x.floor();
        let diff = x - f;
        let r = if diff > 0.5 {
            f + 1.0
        } else if diff < 0.5 {
            f
        } else if (f as i64) % 2 == 0 {
            f
        } else {
            f + 1.0
        };
        return Ok(Value::Num(r));
    }
    let scale = 10f64.powi(d);
    Ok(Value::Num((x * scale).round_ties_even() / scale))
}

fn f_rnd(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = sv;
    if let Some(s) = a.first() {
        if !matches!(s, Value::Null) {
            let seed = want_num(s, "rnd")? as i64;
            i.rng = crate::mt19937::Mt19937::new(seed);
            i.rng_seeded = true;
        }
    }
    if !i.rng_seeded {
        let seed = i.start.elapsed().subsec_nanos() as i64 ^ std::process::id() as i64;
        i.rng = crate::mt19937::Mt19937::new(seed);
        i.rng_seeded = true;
    }
    Ok(Value::Num(i.rng.random()))
}

fn f_time(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res {
    Ok(Value::Num(i.start.elapsed().as_secs_f64()))
}

fn f_wait(_i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let secs = want_num(a.first().unwrap_or(&Value::Null), "wait")?;
    if secs > 0.0 {
        std::thread::sleep(std::time::Duration::from_secs_f64(secs));
    }
    Ok(Value::Null)
}

fn f_version(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res {
    let _ = i;
    Ok(Value::str("miniscript-rs 0.1"))
}

fn f_stackTrace(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res {
    let _ = i;
    Ok(Value::list(vec![]))
}

// ---- extra math / numeric (ported from the Python registration table) ----

fn f_sign(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let x = num_arg(&sv, &a, 0);
    Ok(Value::Num(if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }))
}

fn f_pow(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let x = want_num(a.get(0).unwrap_or(&Value::Null), "pow")?;
    let y = want_num(a.get(1).unwrap_or(&Value::Null), "pow")?;
    if x < 0.0 && y.fract() != 0.0 {
        return Ok(Value::Null);
    }
    let r = x.powf(y);
    if !r.is_finite() && x.is_finite() && y.is_finite() {
        return Ok(Value::Null);
    }
    Ok(Value::Num(r))
}

fn f_log(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let x = want_num(a.get(0).unwrap_or(&Value::Null), "log")?;
    let b = match a.get(1) {
        None | Some(Value::Null) => 10.0,
        Some(v) => v.as_num(),
    };
    if (b - std::f64::consts::E).abs() < 0.000001 {
        return Ok(Value::Num(x.ln()));
    }
    Ok(Value::Num(x.ln() / b.ln()))
}

fn f_pi(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res {
    let _ = i;
    Ok(Value::Num(std::f64::consts::PI))
}

fn bit_helper(a: &[Value], op: u8) -> Res {
    let x = want_num(a.get(0).unwrap_or(&Value::Null), "bitop")?;
    let y = want_num(a.get(1).unwrap_or(&Value::Null), "bitop")?;
    let sx = x < 0.0;
    let sy = y < 0.0;
    let xi = x.abs() as i64;
    let yi = y.abs() as i64;
    let (val, sign) = match op {
        0 => (xi & yi, sx && sy),
        1 => (xi | yi, sx || sy),
        _ => (xi ^ yi, sx != sy),
    };
    Ok(Value::Num(if sign { -(val as f64) } else { val as f64 }))
}

fn f_bitAnd(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res { let _ = i; bit_helper(&a, 0) }
fn f_bitOr(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res { let _ = i; bit_helper(&a, 1) }
fn f_bitXor(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res { let _ = i; bit_helper(&a, 2) }

fn hash_value(v: &Value) -> Res {
    match v {
        Value::Null => Ok(Value::Num(0.0)),
        Value::List(l) => {
            let mut h: u64 = 0;
            for e in l.borrow().iter() {
                let eh = hash_value(e)?.as_num() as u64;
                h = h.wrapping_mul(31).wrapping_add(eh) & 0xFFFF_FFFF;
            }
            Ok(Value::Num(h as f64))
        }
        Value::Map(m) => {
            let mut h: u64 = 0;
            for (k, val) in m.borrow().iter() {
                let kh = hash_value(k)?.as_num() as u64;
                let vh = hash_value(val)?.as_num() as u64;
                h = ((h.wrapping_mul(31).wrapping_add(kh)) ^ vh) & 0xFFFF_FFFF;
            }
            Ok(Value::Num(h as f64))
        }
        Value::Num(n) => {
            if n.fract() == 0.0 && n.abs() < 9e15 {
                Ok(Value::Num(*n))
            } else {
                Ok(Value::Num((n.to_bits() & 0x7FFF_FFFF) as f64))
            }
        }
        Value::Str(s) => {
            let mut h: u32 = 2166136261;
            for b in s.as_bytes() {
                h ^= *b as u32;
                h = h.wrapping_mul(16777619);
            }
            Ok(Value::Num((h & 0x7FFF_FFFF) as f64))
        }
        _ => Ok(Value::Num(0.0)),
    }
}

fn f_hash(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    hash_value(a.get(0).unwrap_or(&Value::Null))
}

fn ref_eq(x: &Value, y: &Value) -> bool {
    match (x, y) {
        (Value::List(a), Value::List(b)) => Rc::ptr_eq(a, b),
        (Value::Map(a), Value::Map(b)) => Rc::ptr_eq(a, b),
        (Value::Func(a), Value::Func(b)) => Rc::ptr_eq(a, b),
        (Value::Intrinsic(a), Value::Intrinsic(b)) => Rc::ptr_eq(a, b),
        (Value::Foreign(a), Value::Foreign(b)) => Rc::ptr_eq(a, b),
        _ => false,
    }
}

fn f_refEquals(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let x = a.get(0).unwrap_or(&Value::Null);
    let y = a.get(1).unwrap_or(&Value::Null);
    let same = match (x, y) {
        (Value::Num(p), Value::Num(q)) => p == q,
        (Value::Str(p), Value::Str(q)) => p == q,
        (Value::Null, Value::Null) => true,
        _ => ref_eq(x, y),
    };
    Ok(Value::Num(if same { 1.0 } else { 0.0 }))
}

fn f_yield(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res {
    let _ = i;
    Ok(Value::Null)
}

fn f_intrinsics(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res {
    let _ = i;
    let mut m = MapT::default();
    for intr in all() {
        m.insert(Value::str(intr.name), Value::Intrinsic(Rc::new(intr)));
    }
    Ok(Value::Map(Rc::new(RefCell::new(m))))
}

// ---- color intrinsics (ANSI escape sequences) ----

macro_rules! color_const {
    ($fname:ident, $s:expr) => {
        fn $fname(_i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res {
            Ok(Value::str($s))
        }
    };
}

color_const!(f_colorReset, "\x1b[0m");
color_const!(f_colorBold, "\x1b[1m");
color_const!(f_colorDim, "\x1b[2m");
color_const!(f_colorUnderline, "\x1b[4m");
color_const!(f_colorBlink, "\x1b[5m");
color_const!(f_colorReverse, "\x1b[7m");
color_const!(f_colorHidden, "\x1b[8m");
color_const!(f_colorBlack, "\x1b[30m");
color_const!(f_colorRed, "\x1b[31m");
color_const!(f_colorGreen, "\x1b[32m");
color_const!(f_colorYellow, "\x1b[33m");
color_const!(f_colorBlue, "\x1b[34m");
color_const!(f_colorMagenta, "\x1b[35m");
color_const!(f_colorCyan, "\x1b[36m");
color_const!(f_colorWhite, "\x1b[37m");
color_const!(f_colorBgBlack, "\x1b[40m");
color_const!(f_colorBgRed, "\x1b[41m");
color_const!(f_colorBgGreen, "\x1b[42m");
color_const!(f_colorBgYellow, "\x1b[43m");
color_const!(f_colorBgBlue, "\x1b[44m");
color_const!(f_colorBgMagenta, "\x1b[45m");
color_const!(f_colorBgCyan, "\x1b[46m");
color_const!(f_colorBgWhite, "\x1b[47m");
color_const!(f_colorBrightBlack, "\x1b[90m");
color_const!(f_colorBrightRed, "\x1b[91m");
color_const!(f_colorBrightGreen, "\x1b[92m");
color_const!(f_colorBrightYellow, "\x1b[93m");
color_const!(f_colorBrightBlue, "\x1b[94m");
color_const!(f_colorBrightMagenta, "\x1b[95m");
color_const!(f_colorBrightCyan, "\x1b[96m");
color_const!(f_colorBrightWhite, "\x1b[97m");
color_const!(f_colorBgBrightBlack, "\x1b[100m");
color_const!(f_colorBgBrightRed, "\x1b[101m");
color_const!(f_colorBgBrightGreen, "\x1b[102m");
color_const!(f_colorBgBrightYellow, "\x1b[103m");
color_const!(f_colorBgBrightBlue, "\x1b[104m");
color_const!(f_colorBgBrightMagenta, "\x1b[105m");
color_const!(f_colorBgBrightCyan, "\x1b[106m");
color_const!(f_colorBgBrightWhite, "\x1b[107m");

fn ansi_arg(a: &[Value], idx: usize) -> i64 {
    a.get(idx).map(|v| v.as_num() as i64).unwrap_or(0)
}

fn f_colorFg256(_i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    Ok(Value::str(format!("\x1b[38;5;{}m", ansi_arg(&a, 0))))
}
fn f_colorBg256(_i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    Ok(Value::str(format!("\x1b[48;5;{}m", ansi_arg(&a, 0))))
}
fn f_colorFgRgb(_i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    Ok(Value::str(format!(
        "\x1b[38;2;{};{};{}m",
        ansi_arg(&a, 0),
        ansi_arg(&a, 1),
        ansi_arg(&a, 2)
    )))
}
fn f_colorBgRgb(_i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    Ok(Value::str(format!(
        "\x1b[48;2;{};{};{}m",
        ansi_arg(&a, 0),
        ansi_arg(&a, 1),
        ansi_arg(&a, 2)
    )))
}

// ---- io ----

fn f_print(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let s = a.first().cloned().unwrap_or(Value::str(""));
    let text = match &s {
        Value::Null => "null".to_string(),
        v => v.display(),
    };
    match a.get(1) {
        None | Some(Value::Null) => i.write_str(&format!("{}\n", text)),
        Some(d) => i.write_str(&format!("{}{}", text, d.display())),
    }
    Ok(Value::Null)
}

fn f_input(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    if let Some(p) = a.first() {
        if !matches!(p, Value::Null) && p.display() != "" {
            i.write_str(&p.display());
        }
    }
    let mut line = String::new();
    match std::io::BufRead::read_line(&mut std::io::stdin().lock(), &mut line) {
        Ok(0) | Err(_) => return Ok(Value::Null),
        Ok(_) => {}
    }
    Ok(Value::str(line.trim_end_matches('\n').trim_end_matches('\r').to_string()))
}

fn f_fileRead(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let p = a.first().cloned().ok_or_else(|| Signal::Err(crate::error::MsErr::ty("fileRead: path is required")))?;
    match std::fs::read_to_string(p.display()) {
        Ok(s) => Ok(Value::str(s)),
        Err(_) => Ok(Value::Null),
    }
}

fn f_fileWrite(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let p = a.first().cloned().ok_or_else(|| Signal::Err(crate::error::MsErr::ty("fileWrite: path is required")))?;
    let text = a.get(1).map(|v| v.display()).unwrap_or_default();
    std::fs::write(p.display(), text)
        .map_err(|e| Signal::Err(crate::error::MsErr::ty(format!("fileWrite: {}", e))))?;
    Ok(Value::Null)
}

// ---- conversion ----

fn f_str(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let x = a.first().cloned().unwrap_or(Value::str(""));
    Ok(Value::str(match x {
        Value::Null => "".to_string(),
        v => v.display(),
    }))
}

fn f_toString(_i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let x = arg0(&sv, &a);
    Ok(Value::str(match x {
        Value::Null => "".to_string(),
        v => v.display(),
    }))
}

fn f_val(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let x = arg0(&sv, &a);
    match x {
        Value::Null => Ok(Value::Null),
        Value::Num(n) => Ok(Value::Num(n)),
        Value::Str(s) => {
            let t = s.trim().to_string();
            if t.is_empty() {
                return Ok(Value::Null);
            }
            if let Ok(v) = t.parse::<i64>() {
                return Ok(Value::Num(v as f64));
            }
            if let Ok(v) = t.parse::<f64>() {
                return Ok(Value::Num(v));
            }
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    }
}

fn f_char(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let c = want_num(a.first().unwrap_or(&Value::Null), "char")?;
    Ok(Value::str(char::from_u32(c as u32).unwrap_or('\u{fffd}').to_string()))
}

fn f_code(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let x = arg0(&sv, &a);
    match x {
        Value::Str(s) => match s.chars().next() {
            Some(c) => Ok(Value::Num(c as u32 as f64)),
            None => Ok(Value::Null),
        },
        _ => Ok(Value::Null),
    }
}

// ---- containers / strings ----

fn f_len(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    Ok(match s {
        Value::List(l) => Value::Num(l.borrow().len() as f64),
        Value::Str(s) => Value::Num(s.chars().count() as f64),
        Value::Map(m) => Value::Num(m.borrow().len() as f64),
        _ => Value::Null,
    })
}

fn f_upper(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    match s {
        Value::Str(s) => Ok(Value::str(s.to_uppercase())),
        v => Ok(v.clone()),
    }
}

fn f_lower(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    match s {
        Value::Str(s) => Ok(Value::str(s.to_lowercase())),
        v => Ok(v.clone()),
    }
}

fn f_indexOf(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    let value = if !matches!(sv, Value::Null) { a.first().cloned().unwrap_or(Value::Null) } else { a.get(1).cloned().unwrap_or(Value::Null) };
    let after = if !matches!(sv, Value::Null) { a.get(1).cloned() } else { a.get(2).cloned() };
    match &s {
        Value::List(l) => {
            let l = l.borrow();
            let mut start = 0usize;
            if let Some(after) = after {
                let ai = match &after { Value::Num(n) => *n as i64, _ => 0 };
                if ai < -1 {
                    return Ok(Value::Null);
                }
                if ai >= l.len() as i64 - 1 {
                    return Ok(Value::Null);
                }
                start = (ai + 1) as usize;
            }
            for k in start..l.len() {
                if ms_eq(&l[k], &value) {
                    return Ok(Value::Num(k as f64));
                }
            }
            Ok(Value::Null)
        }
        Value::Str(st) => {
            let needle = match &value {
                Value::Str(n) => n.as_ref().clone(),
                _ => return Ok(Value::Null),
            };
            let chars = chars_of(&st);
            let nchars = chars_of(&needle);
            let mut start = 0usize;
            if let Some(after) = after {
                let ai = match &after { Value::Num(n) => *n as i64, _ => 0 };
                if ai < -1 || ai >= chars.len() as i64 - 1 {
                    return Ok(Value::Null);
                }
                start = (ai + 1) as usize;
            }
            if nchars.is_empty() {
                return Ok(Value::Num(start as f64));
            }
            let mut k = start;
            while k + nchars.len() <= chars.len() {
                if chars[k..k + nchars.len()] == nchars[..] {
                    return Ok(Value::Num(k as f64));
                }
                k += 1;
            }
            Ok(Value::Null)
        }
        Value::Map(m) => {
            let m = m.borrow();
            let mut saw = matches!(after.as_ref(), Some(Value::Null));
            for (k, v) in m.iter() {
                if !saw {
                    if ms_eq(k, after.as_ref().unwrap_or(&Value::Null)) {
                        saw = true;
                    }
                } else if ms_eq(v, &value) {
                    return Ok(k.clone());
                }
            }
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    }
}

fn f_insert(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    let off = if matches!(sv, Value::Null) { 1usize } else { 0usize };
    let index = a.get(off).cloned().ok_or_else(|| Signal::Err(crate::error::MsErr::ty("insert: index argument required")))?;
    let value = a.get(off + 1).cloned().unwrap_or(Value::Null);
    if let Value::Map(m) = &s {
        m.borrow_mut().insert(index, value);
        return Ok(s.clone());
    }
    let idx = want_num(&index, "insert")? as i64;
    match &s {
        Value::List(l) => {
            let n = l.borrow().len() as i64;
            let mut idx = idx;
            if idx < 0 {
                idx += n + 1;
            }
            if idx < 0 || idx > n {
                return err(crate::error::MsErr::idx("insert: index out of range"));
            }
            l.borrow_mut().insert(idx as usize, value);
            Ok(s.clone())
        }
        Value::Str(st) => {
            let chars = chars_of(&st);
            let n = chars.len() as i64;
            let mut idx = idx;
            if idx < 0 {
                idx += n + 1;
            }
            if idx < 0 || idx > n {
                return err(crate::error::MsErr::idx("insert: index out of range"));
            }
            let ins: String = value.display();
            let mut out = String::new();
            for (k, c) in chars.iter().enumerate() {
                if k as i64 == idx {
                    out.push_str(&ins);
                }
                out.push(*c);
            }
            if idx == n {
                out.push_str(&ins);
            }
            Ok(Value::str(out))
        }
        Value::Map(m) => {
            m.borrow_mut().insert(index, value);
            Ok(s.clone())
        }
        v => err(crate::error::MsErr::ty(format!(
            "insert called on invalid type {}",
            crate::format::type_name(&v)
        ))),
    }
}

fn f_remove(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    let off = if matches!(sv, Value::Null) { 1usize } else { 0usize };
    let k = a.get(off).cloned().unwrap_or(Value::Null);
    match &s {
        Value::Map(m) => {
            if m.borrow_mut().shift_remove(&k).is_some() {
                Ok(Value::Num(1.0))
            } else {
                Ok(Value::Num(0.0))
            }
        }
        Value::List(l) => {
            if matches!(k, Value::Null) {
                return err(crate::error::MsErr::ty("argument to 'remove' must not be null"));
            }
            let n = l.borrow().len() as i64;
            let mut idx = want_num(&k, "remove")? as i64;
            if idx < 0 {
                idx += n;
            }
            if idx < 0 || idx >= n {
                return err(crate::error::MsErr::idx("Index Error (list index out of range)"));
            }
            l.borrow_mut().remove(idx as usize);
            Ok(Value::Null)
        }
        Value::Str(st) => {
            if matches!(k, Value::Null) {
                return err(crate::error::MsErr::ty("argument to 'remove' must not be null"));
            }
            let sub = k.display();
            if let Some(pos) = st.find(&sub) {
                Ok(Value::str(format!("{}{}", &st[..pos], &st[pos + sub.len()..])))
            } else {
                Ok(s.clone())
            }
        }
        _ => err(crate::error::MsErr::ty("Type Error: 'remove' requires map, list, or string")),
    }
}

fn f_replace(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    let off = if matches!(sv, Value::Null) { 1usize } else { 0usize };
    let oldval = a.get(off).cloned().unwrap_or(Value::Null);
    let newval = a.get(off + 1).cloned().unwrap_or(Value::Null);
    let maxcount = a.get(off + 2).cloned().unwrap_or(Value::Null);
    let mc: i64 = match maxcount {
        Value::Null => -1,
        v => {
            let m = want_num(&v, "replace")? as i64;
            if m < 1 {
                return Ok(s.clone());
            }
            m
        }
    };
    match &s {
        Value::Str(st) => {
            let old = match &oldval {
                Value::Str(o) => o.as_ref().clone(),
                v => v.display(),
            };
            let new = match &newval {
                Value::Str(n) => n.as_ref().clone(),
                v => v.display(),
            };
            if old.is_empty() {
                return Ok(s.clone());
            }
            let mut out = String::new();
            let mut count = 0i64;
            let mut rest = st.as_str();
            while let Some(pos) = rest.find(&old) {
                if mc >= 0 && count == mc {
                    break;
                }
                out.push_str(&rest[..pos]);
                out.push_str(&new);
                rest = &rest[pos + old.len()..];
                count += 1;
            }
            out.push_str(rest);
            Ok(Value::str(out))
        }
        Value::List(l) => {
            let mut count = 0i64;
            let mut out = Vec::new();
            for v in l.borrow().iter() {
                if (mc < 0 || count < mc) && ms_eq(v, &oldval) {
                    out.push(newval.clone());
                    count += 1;
                } else {
                    out.push(v.clone());
                }
            }
            *l.borrow_mut() = out;
            Ok(s.clone())
        }
        Value::Map(m) => {
            let mut count = 0i64;
            let mut changes = Vec::new();
            for (k, v) in m.borrow().iter() {
                if (mc < 0 || count < mc) && ms_eq(v, &oldval) {
                    changes.push(k.clone());
                    count += 1;
                }
            }
            for k in changes {
                m.borrow_mut().insert(k, newval.clone());
            }
            Ok(s.clone())
        }
        v => Ok(v.clone()),
    }
}

fn f_split(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let off = if matches!(sv, Value::Null) { 1usize } else { 0usize };
    let s = arg0(&sv, &a);
    let delim = match a.get(off) {
        None | Some(Value::Null) => " ".to_string(),
        Some(d) => d.display(),
    };
    let mc: i64 = match a.get(off + 1) {
        None | Some(Value::Null) => -1,
        Some(v) => want_num(v, "split")? as i64,
    };
    let st = match &s {
        Value::Str(x) => x.as_ref().clone(),
        v => v.display(),
    };
    let chars = chars_of(&st);
    let dchars = chars_of(&delim);
    let mut result: Vec<Value> = Vec::new();
    let mut pos = 0usize;
    let n = chars.len();
    while pos < n {
        let next_pos = if mc >= 0 && result.len() as i64 == mc - 1 {
            n
        } else if delim.is_empty() {
            pos + 1
        } else {
            let mut found = None;
            let mut k = pos;
            while k + dchars.len() <= n {
                if chars[k..k + dchars.len()] == dchars[..] {
                    found = Some(k);
                    break;
                }
                k += 1;
            }
            match found {
                Some(k) => k,
                None => n,
            }
        };
        let seg: String = chars[pos..next_pos.min(n)].iter().collect();
        result.push(Value::str(seg));
        pos = next_pos + dchars.len();
        if pos == n && !dchars.is_empty() {
            result.push(Value::str(""));
        }
    }
    Ok(Value::list(result))
}

fn f_join(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let off = if matches!(sv, Value::Null) { 1usize } else { 0usize };
    let s = arg0(&sv, &a);
    let delim = match a.get(off) {
        None | Some(Value::Null) => " ".to_string(),
        Some(d) => d.display(),
    };
    match &s {
        Value::List(l) => {
            let parts: Vec<String> = l
                .borrow()
                .iter()
                .map(|v| if matches!(v, Value::Null) { String::new() } else { v.display() })
                .collect();
            Ok(Value::str(parts.join(&delim)))
        }
        v => Ok(v.clone()),
    }
}

fn f_push(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let off = if matches!(sv, Value::Null) { 1usize } else { 0usize };
    let value = a.get(off).cloned().unwrap_or(Value::Null);
    match &sv {
        Value::List(l) => {
            l.borrow_mut().push(value);
            Ok(sv)
        }
        Value::Map(m) => {
            m.borrow_mut().insert(value, Value::num(1.0));
            Ok(sv)
        }
        _ => err(crate::error::MsErr::ty("Type Error: push called on invalid type")),
    }
}

fn f_pop(i: &mut Interp, sv: Value, _a: Vec<Value>) -> Res {
    let _ = i;
    match sv {
        Value::List(l) => Ok(l.borrow_mut().pop().unwrap_or(Value::Null)),
        Value::Map(m) => {
            let mut mb = m.borrow_mut();
            if mb.is_empty() {
                return Ok(Value::Null);
            }
            let key = mb.keys().next().cloned().unwrap();
            mb.shift_remove(&key);
            drop(mb);
            Ok(key)
        }
        _ => Ok(Value::Null),
    }
}

fn f_pull(i: &mut Interp, sv: Value, _a: Vec<Value>) -> Res {
    let _ = i;
    match sv {
        Value::List(l) => {
            let mut lb = l.borrow_mut();
            if lb.is_empty() {
                return Ok(Value::Null);
            }
            Ok(lb.remove(0))
        }
        Value::Map(m) => {
            let mut mb = m.borrow_mut();
            if mb.is_empty() {
                return Ok(Value::Null);
            }
            let key = mb.keys().next().cloned().unwrap();
            mb.shift_remove(&key);
            drop(mb);
            Ok(key)
        }
        _ => Ok(Value::Null),
    }
}

fn f_indexes(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    match s {
        Value::Map(m) => Ok(Value::list(m.borrow().keys().cloned().collect())),
        Value::Str(st) => Ok(Value::list((0..st.chars().count()).map(|k| Value::Num(k as f64)).collect())),
        Value::List(l) => Ok(Value::list((0..l.borrow().len()).map(|k| Value::Num(k as f64)).collect())),
        _ => Ok(Value::Null),
    }
}

fn f_values(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    match s {
        Value::Map(m) => Ok(Value::list(m.borrow().values().cloned().collect())),
        Value::Str(st) => Ok(Value::list(st.chars().map(|c| Value::str(c.to_string())).collect())),
        Value::List(l) => Ok(Value::list(l.borrow().clone())),
        _ => Ok(Value::Null),
    }
}

fn f_hasIndex(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    let off = if matches!(sv, Value::Null) { 1usize } else { 0usize };
    let idx = a.get(off).cloned().unwrap_or(Value::Null);
    match &s {
        Value::List(l) => {
            let n = l.borrow().len() as i64;
            let k = match &idx { Value::Num(x) => *x as i64, _ => 0 };
            Ok(Value::Num(((-n <= k) && (k < n)) as i64 as f64))
        }
        Value::Str(st) => {
            let n = st.chars().count() as i64;
            let k = match &idx { Value::Num(x) => *x as i64, _ => 0 };
            Ok(Value::Num(((-n <= k) && (k < n)) as i64 as f64))
        }
        Value::Map(m) => Ok(Value::Num(m.borrow().contains_key(&idx) as i64 as f64)),
        _ => Ok(Value::Null),
    }
}

fn f_sum(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let s = arg0(&sv, &a);
    let mut total = 0.0;
    let vals: Vec<Value> = match s {
        Value::List(l) => l.borrow().clone(),
        Value::Map(m) => m.borrow().values().cloned().collect(),
        _ => vec![],
    };
    for v in vals {
        total += to_double(&v);
    }
    Ok(Value::Num(total))
}

fn to_double(v: &Value) -> f64 {
    match v {
        Value::Num(n) => *n,
        Value::Null => 0.0,
        Value::Str(s) => {
            let t = s.trim();
            t.parse::<f64>().unwrap_or(0.0)
        }
        _ => 0.0,
    }
}

fn value_compare(x: &Value, y: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if matches!(x, Value::Null) {
        return if matches!(y, Value::Null) { Ordering::Equal } else { Ordering::Greater };
    }
    if matches!(y, Value::Null) {
        return Ordering::Less;
    }
    if matches!(x, Value::Str(_)) || matches!(y, Value::Str(_)) {
        return x.display().cmp(&y.display());
    }
    if x.is_num() && y.is_num() {
        let (a, b) = (x.as_num(), y.as_num());
        return a.partial_cmp(&b).unwrap_or(Ordering::Equal);
    }
    Ordering::Equal
}

fn member_soft(i: &mut Interp, item: &Value, name: &str) -> Value {
    match i.member_read(item, name) {
        Ok(v) => v,
        Err(_) => Value::Null,
    }
}

fn f_sort(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let off = if matches!(sv, Value::Null) { 1usize } else { 0usize };
    let s = arg0(&sv, &a);
    let bykey = a.get(off).cloned().unwrap_or(Value::Null);
    let ascending = a.get(off + 1).cloned().unwrap_or(Value::num(1.0));
    let l = match &s {
        Value::List(l) if l.borrow().len() >= 2 => l.clone(),
        _ => return Ok(s),
    };
    let asc = if matches!(ascending, Value::Null) { true } else { ascending.truth() };
    let key_name = match &bykey {
        Value::Str(k) => Some(k.as_ref().clone()),
        _ => None,
    };
    let mut items = l.borrow().clone();
    items.sort_by(|x, y| {
        let c = match &key_name {
            None => value_compare(x, y),
            Some(k) => {
                let kvx = member_soft(i, x, k);
                let kvy = member_soft(i, y, k);
                value_compare(&kvx, &kvy)
            }
        };
        if asc { c } else { c.reverse() }
    });
    *l.borrow_mut() = items;
    Ok(s)
}

fn f_shuffle(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let s = arg0(&sv, &a);
    if !i.rng_seeded {
        let seed = i.start.elapsed().subsec_nanos() as i64 ^ std::process::id() as i64;
        i.rng = crate::mt19937::Mt19937::new(seed);
        i.rng_seeded = true;
    }
    match &s {
        Value::List(l) => {
            let mut items = l.borrow().clone();
            let n = items.len() as u32;
            if n > 1 {
                let mut idx = n - 1;
                while idx >= 1 {
                    let j = i.rng.randbelow(idx + 1) as usize;
                    items.swap(idx as usize, j);
                    idx -= 1;
                }
            }
            *l.borrow_mut() = items;
        }
        Value::Map(m) => {
            let keys: Vec<Value> = m.borrow().keys().cloned().collect();
            let mut vals: Vec<Value> = keys.iter().map(|k| m.borrow().get(k).cloned().unwrap_or(Value::Null)).collect();
            let n = vals.len() as u32;
            if n > 1 {
                let mut idx = n - 1;
                while idx >= 1 {
                    let j = i.rng.randbelow(idx + 1) as usize;
                    vals.swap(idx as usize, j);
                    idx -= 1;
                }
            }
            for (k, v) in keys.into_iter().zip(vals.into_iter()) {
                m.borrow_mut().insert(k, v);
            }
        }
        _ => {}
    }
    Ok(s)
}

fn f_slice(i: &mut Interp, sv: Value, a: Vec<Value>) -> Res {
    let o = if matches!(sv, Value::Null) { a.first().cloned().unwrap_or(Value::Null) } else { sv.clone() };
    let off = if matches!(sv, Value::Null) { 1usize } else { 0usize };
    let f = a.get(off).cloned().unwrap_or(Value::Null);
    let t = a.get(off + 1).cloned().unwrap_or(Value::Null);
    i.slice(&o, &f, &t)
}

fn f_range(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let _ = i;
    let fv = want_num(a.first().unwrap_or(&Value::Null), "range")?;
    let tv = want_num(a.get(1).unwrap_or(&Value::Num(0.0)), "range")?;
    let st = match a.get(2) {
        None | Some(Value::Null) => {
            if tv >= fv {
                1.0
            } else {
                -1.0
            }
        }
        Some(s) => want_num(s, "range")?,
    };
    if st == 0.0 {
        return err(crate::error::MsErr::ty("range() error (step==0)"));
    }
    let mut out = Vec::new();
    let mut v = fv;
    if st > 0.0 {
        while v <= tv {
            out.push(Value::Num(v));
            v += st;
        }
    } else {
        while v >= tv {
            out.push(Value::Num(v));
            v += st;
        }
    }
    Ok(Value::list(out))
}

// ---- type objects ----

fn f_number(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res { let _ = i; Ok(Value::Type("number")) }
fn f_string(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res { let _ = i; Ok(Value::Type("string")) }
fn f_list(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res { let _ = i; Ok(Value::Type("list")) }
fn f_map(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res { let _ = i; Ok(Value::Type("map")) }
fn f_funcRef(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res { let _ = i; Ok(Value::Type("function")) }
fn f_function(i: &mut Interp, _sv: Value, _a: Vec<Value>) -> Res { let _ = i; Ok(Value::Type("function")) }
fn f_pyimport(i: &mut Interp, _sv: Value, a: Vec<Value>) -> Res {
    let name = a.first().map(|v| v.display()).unwrap_or_default();
    match i.native_modules.get(&name) {
        Some(v) => Ok(v.clone()),
        None => err(crate::error::MsErr::new(
            "E_IMPORT",
            format!("pyimport: unknown module '{}'", name),
        )),
    }
}

macro_rules! reg {
    ($name:expr, $params:expr, $ss:expr, $f:expr) => {
        intr($name, $params, $ss, $f)
    };
}

fn all() -> Vec<Intrinsic> {
    vec![
        reg!("abs", &["x"], true, f_abs),
        reg!("bitAnd", &["x", "y"], false, f_bitAnd),
        reg!("bitOr", &["x", "y"], false, f_bitOr),
        reg!("bitXor", &["x", "y"], false, f_bitXor),
        reg!("acos", &["x"], true, f_acos),
        reg!("asin", &["x"], true, f_asin),
        reg!("atan", &["y", "x"], false, f_atan),
        reg!("atan2", &["y", "x"], false, f_atan2),
        reg!("ceil", &["x"], true, f_ceil),
        reg!("char", &["code"], false, f_char),
        reg!("code", &["x"], true, f_code),
        reg!("cos", &["x"], true, f_cos),
        reg!("fileRead", &["path"], false, f_fileRead),
        reg!("fileWrite", &["path", "text"], false, f_fileWrite),
        reg!("floor", &["x"], true, f_floor),
        reg!("funcRef", &[], false, f_funcRef),
        reg!("function", &[], false, f_function),
        reg!("hasIndex", &["index"], true, f_hasIndex),
        reg!("hash", &["x"], false, f_hash),
        reg!("indexOf", &["value", "after"], true, f_indexOf),
        reg!("input", &["prompt"], false, f_input),
        reg!("intrinsics", &[], false, f_intrinsics),
        reg!("insert", &["index", "value"], true, f_insert),
        reg!("join", &["delimiter"], true, f_join),
        reg!("len", &[], true, f_len),
        reg!("list", &[], false, f_list),
        reg!("lower", &[], true, f_lower),
        reg!("map", &[], false, f_map),
        reg!("number", &[], false, f_number),
        reg!("pi", &[], false, f_pi),
        reg!("pow", &["x", "y"], false, f_pow),
        reg!("refEquals", &["a", "b"], false, f_refEquals),
        reg!("sign", &["x"], false, f_sign),
        reg!("log", &["x", "base"], false, f_log),
        reg!("pop", &[], true, f_pop),
        reg!("print", &["s", "delimiter"], false, f_print),
        reg!("pull", &[], true, f_pull),
        reg!("push", &["value"], true, f_push),
        reg!("pyimport", &["name"], false, f_pyimport),
        reg!("range", &["from", "to", "step"], false, f_range),
        reg!("remove", &["key"], true, f_remove),
        reg!("replace", &["oldval", "newval", "maxCount"], true, f_replace),
        reg!("rnd", &["seed"], false, f_rnd),
        reg!("round", &["x", "decimalPlaces"], false, f_round),
        reg!("sin", &["x"], true, f_sin),
        reg!("indexes", &[], true, f_indexes),
        reg!("slice", &["from", "to"], true, f_slice),
        reg!("sort", &["byKey", "ascending"], true, f_sort),
        reg!("shuffle", &[], true, f_shuffle),
        reg!("split", &["delimiter", "maxCount"], true, f_split),
        reg!("sqrt", &["x"], true, f_sqrt),
        reg!("stackTrace", &[], false, f_stackTrace),
        reg!("str", &["x"], false, f_str),
        reg!("string", &[], false, f_string),
        reg!("sum", &[], true, f_sum),
        reg!("tan", &["x"], true, f_tan),
        reg!("time", &[], false, f_time),
        reg!("toString", &[], true, f_toString),
        reg!("upper", &[], true, f_upper),
        reg!("val", &["x"], true, f_val),
        reg!("values", &[], true, f_values),
        reg!("wait", &["seconds"], false, f_wait),
        reg!("version", &[], false, f_version),
        reg!("yield", &[], false, f_yield),
        reg!("colorReset", &[], false, f_colorReset),
        reg!("colorBold", &[], false, f_colorBold),
        reg!("colorDim", &[], false, f_colorDim),
        reg!("colorUnderline", &[], false, f_colorUnderline),
        reg!("colorBlink", &[], false, f_colorBlink),
        reg!("colorReverse", &[], false, f_colorReverse),
        reg!("colorHidden", &[], false, f_colorHidden),
        reg!("colorBlack", &[], false, f_colorBlack),
        reg!("colorRed", &[], false, f_colorRed),
        reg!("colorGreen", &[], false, f_colorGreen),
        reg!("colorYellow", &[], false, f_colorYellow),
        reg!("colorBlue", &[], false, f_colorBlue),
        reg!("colorMagenta", &[], false, f_colorMagenta),
        reg!("colorCyan", &[], false, f_colorCyan),
        reg!("colorWhite", &[], false, f_colorWhite),
        reg!("colorBgBlack", &[], false, f_colorBgBlack),
        reg!("colorBgRed", &[], false, f_colorBgRed),
        reg!("colorBgGreen", &[], false, f_colorBgGreen),
        reg!("colorBgYellow", &[], false, f_colorBgYellow),
        reg!("colorBgBlue", &[], false, f_colorBgBlue),
        reg!("colorBgMagenta", &[], false, f_colorBgMagenta),
        reg!("colorBgCyan", &[], false, f_colorBgCyan),
        reg!("colorBgWhite", &[], false, f_colorBgWhite),
        reg!("colorBrightBlack", &[], false, f_colorBrightBlack),
        reg!("colorBrightRed", &[], false, f_colorBrightRed),
        reg!("colorBrightGreen", &[], false, f_colorBrightGreen),
        reg!("colorBrightYellow", &[], false, f_colorBrightYellow),
        reg!("colorBrightBlue", &[], false, f_colorBrightBlue),
        reg!("colorBrightMagenta", &[], false, f_colorBrightMagenta),
        reg!("colorBrightCyan", &[], false, f_colorBrightCyan),
        reg!("colorBrightWhite", &[], false, f_colorBrightWhite),
        reg!("colorBgBrightBlack", &[], false, f_colorBgBrightBlack),
        reg!("colorBgBrightRed", &[], false, f_colorBgBrightRed),
        reg!("colorBgBrightGreen", &[], false, f_colorBgBrightGreen),
        reg!("colorBgBrightYellow", &[], false, f_colorBgBrightYellow),
        reg!("colorBgBrightBlue", &[], false, f_colorBgBrightBlue),
        reg!("colorBgBrightMagenta", &[], false, f_colorBgBrightMagenta),
        reg!("colorBgBrightCyan", &[], false, f_colorBgBrightCyan),
        reg!("colorBgBrightWhite", &[], false, f_colorBgBrightWhite),
        reg!("colorFg256", &["n"], false, f_colorFg256),
        reg!("colorBg256", &["n"], false, f_colorBg256),
        reg!("colorFgRgb", &["r", "g", "b"], false, f_colorFgRgb),
        reg!("colorBgRgb", &["r", "g", "b"], false, f_colorBgRgb),
    ]
}
