//! The MiniScript value model, ported from the Python runtime's value
//! mapping: null/number/string/list/map/function plus native host objects.

use crate::error::{HostObj, Intrinsic, Closure};
use crate::format;
use indexmap::IndexMap;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

pub type MapT = IndexMap<Value, Value>;

#[derive(Clone)]
pub enum Value {
    Null,
    Num(f64),
    Str(Rc<String>),
    List(Rc<RefCell<Vec<Value>>>),
    Map(Rc<RefCell<MapT>>),
    Func(Rc<Closure>),
    Intrinsic(Rc<Intrinsic>),
    /// Type object: `number`, `string`, `list`, `map`, `function`, `funcRef`.
    Type(&'static str),
    /// Native host object (gui widgets, native modules...).
    Foreign(Rc<dyn HostObj>),
}

impl Value {
    pub fn num(n: f64) -> Value {
        Value::Num(n)
    }
    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(Rc::new(s.into()))
    }
    pub fn list(v: Vec<Value>) -> Value {
        Value::List(Rc::new(RefCell::new(v)))
    }
    pub fn map(m: MapT) -> Value {
        Value::Map(Rc::new(RefCell::new(m)))
    }
    pub fn int_map(pairs: Vec<(&str, Value)>) -> Value {
        let mut m = MapT::new();
        for (k, v) in pairs {
            m.insert(Value::str(k), v);
        }
        Value::map(m)
    }

    pub fn is_num(&self) -> bool {
        matches!(self, Value::Num(_))
    }

    pub fn as_num(&self) -> f64 {
        match self {
            Value::Num(n) => *n,
            Value::Null => 0.0,
            _ => 0.0, // callers pre-check is_num; default 0 like _ms_asnum(null)
        }
    }

    /// _ms_truth: plain truthiness used by `if`/`while`.
    pub fn truth(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Num(n) => *n != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::List(l) => !l.borrow().is_empty(),
            Value::Map(m) => !m.borrow().is_empty(),
            _ => true,
        }
    }

    /// _ms_prob: numeric projection used by and/or.
    pub fn prob(&self) -> f64 {
        match self {
            Value::Null => 0.0,
            Value::Num(n) => *n,
            v => {
                if v.truth() {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }

    /// _ms_truly
    pub fn truly(&self) -> bool {
        match self {
            Value::Num(n) => *n as i64 != 0,
            v => v.truth(),
        }
    }
}

pub fn clamp01(x: f64) -> f64 {
    if x.is_nan() {
        return 0.0;
    }
    let x = if x < 0.0 { -x } else { x };
    if x > 1.0 {
        return 1.0;
    }
    if x < 0.0 {
        return 0.0;
    }
    x
}

pub fn ms_and(a: &Value, b: Value) -> Value {
    let fa = a.prob();
    if fa == 0.0 {
        return Value::Num(0.0);
    }
    Value::Num(clamp01(fa * b.prob()))
}

pub fn ms_or(a: &Value, b: Value) -> Value {
    if a.truly() {
        return Value::Num(1.0);
    }
    let fa = a.prob();
    let fb = b.prob();
    Value::Num(clamp01(fa + fb - fa * fb))
}

pub fn ms_not(v: &Value) -> Value {
    match v {
        Value::Num(n) => Value::Num(1.0 - clamp01(*n)),
        v => Value::Num(if v.truth() { 0.0 } else { 1.0 }),
    }
}

pub fn ms_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Null, _) | (_, Value::Null) => false,
        (Value::Num(x), Value::Num(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::List(x), Value::List(y)) => {
            let x = x.borrow();
            let y = y.borrow();
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| ms_eq(u, v))
        }
        (Value::Map(x), Value::Map(y)) => {
            let x = x.borrow();
            let y = y.borrow();
            x.len() == y.len()
                && x.iter().all(|(k, v)| match y.get(k) {
                    Some(w) => ms_eq(v, w),
                    None => false,
                })
        }
        (Value::Func(x), Value::Func(y)) => Rc::ptr_eq(x, y),
        (Value::Intrinsic(x), Value::Intrinsic(y)) => Rc::ptr_eq(x, y),
        (Value::Type(x), Value::Type(y)) => x == y,
        (Value::Foreign(x), Value::Foreign(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

pub fn ms_cmp(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Num(x), Value::Num(y)) => x.partial_cmp(y),
        (Value::Str(x), Value::Str(y)) => Some(x.as_str().cmp(y.as_str())),
        _ => None,
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        ms_eq(self, other)
    }
}

impl Eq for Value {}

impl Hash for Value {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Value::Null => state.write_u8(0),
            Value::Num(n) => {
                state.write_u8(1);
                // -0.0 == 0.0; normalize so hash matches eq.
                let n = if *n == 0.0 { 0.0 } else { *n };
                n.to_bits().hash(state);
            }
            Value::Str(s) => {
                state.write_u8(2);
                s.hash(state);
            }
            Value::List(l) => {
                state.write_u8(3);
                for v in l.borrow().iter() {
                    v.hash(state);
                }
            }
            Value::Map(m) => {
                state.write_u8(4);
                for (k, v) in m.borrow().iter() {
                    k.hash(state);
                    v.hash(state);
                }
            }
            Value::Func(f) => {
                state.write_u8(5);
                (Rc::as_ptr(f) as usize).hash(state);
            }
            Value::Intrinsic(i) => {
                state.write_u8(6);
                (Rc::as_ptr(i) as usize).hash(state);
            }
            Value::Type(t) => {
                state.write_u8(7);
                t.hash(state);
            }
            Value::Foreign(o) => {
                state.write_u8(8);
                let mut h = DefaultHasher::new();
                o.display().hash(&mut h);
                h.finish().hash(state);
            }
        }
    }
}

impl Value {
    /// `print` view.
    pub fn display(&self) -> String {
        format::display(self)
    }
}
