//! Port of `_ms_format_number` / `_ms_display` / `_ms_code_form` from the
//! Python runtime prelude, so numbers and containers print identically.

use crate::value::Value;
use std::rc::Rc;

pub fn format_number(n: f64) -> String {
    if n.is_nan() {
        return "nan".to_string();
    }
    if n == 0.0 {
        return "0".to_string();
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    if n == f64::INFINITY {
        return "Infinity".to_string();
    }
    if n == f64::NEG_INFINITY {
        return "-Infinity".to_string();
    }
    if n > 1e10 || n < -1e10 || (-1e-6 < n && n < 1e-6) {
        // Python "{:.6e}" then re-exponent as E+ddd / E-00 style.
        let s = format!("{:.6e}", n); // e.g. "1.234500e-7"
        let (mant, expstr) = s.split_once('e').unwrap();
        let exp: i32 = expstr.parse().unwrap();
        let sign = if exp >= 0 { "+" } else { "-" };
        let mut result = format!("{}E{}{:03}", mant, sign, exp.abs());
        if result.contains("E-00") {
            result = result.replace("E-00", "E-0");
        }
        return result;
    }
    let mut s = format!("{:.6}", n);
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.push('0');
    }
    if s == "-0" {
        s = "0".to_string();
    }
    s
}

pub fn code_form(v: &Value, depth: i32) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Num(n) => format_number(*n),
        Value::Str(s) => format!("\"{}\"", s.replace('"', "\"\"")),
        Value::List(l) => {
            if depth <= 0 {
                return "[...]".to_string();
            }
            let parts: Vec<String> =
                l.borrow().iter().map(|e| code_form(e, depth - 1)).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Map(m) => {
            if depth <= 0 {
                return "{...}".to_string();
            }
            let parts: Vec<String> = m
                .borrow()
                .iter()
                .map(|(k, val)| {
                    format!("{}: {}", code_form(k, depth - 1), code_form(val, depth - 1))
                })
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
        Value::Func(f) => {
            let ps: Vec<&str> = f.params.iter().map(|(p, _)| p.as_str()).collect();
            format!("FUNCTION({})", ps.join(", "))
        }
        Value::Intrinsic(i) => format!("FUNCTION({})", i.params.join(", ")),
        Value::Type(t) => format!("<type {}>", t),
        Value::Foreign(o) => o.display(),
    }
}

/// `print`/`str` view of a value (strings render bare, numbers formatted,
/// containers rendered as code at depth 3).
pub fn display(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Str(s) => s.as_ref().clone(),
        _ => code_form(v, 3),
    }
}

/// Repr-ish form used inside error messages.
pub fn code_form_top(v: &Value) -> String {
    code_form(v, 3)
}

pub fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Num(_) => "number",
        Value::Str(_) => "string",
        Value::List(_) => "list",
        Value::Map(_) => "map",
        Value::Func(_) | Value::Intrinsic(_) => "function",
        Value::Type(_) => "type",
        Value::Foreign(o) => o.type_name(),
    }
}

pub fn quote_str(s: &Rc<String>) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
