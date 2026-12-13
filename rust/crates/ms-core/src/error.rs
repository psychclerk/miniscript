use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

/// Runtime error with a MiniScript error code (E_LEXER, E_TYPE, ...).
#[derive(Clone, Debug)]
pub struct MsErr {
    pub code: String,
    pub msg: String,
    pub line: Option<u32>,
    /// Function names of the active call chain (innermost last).
    pub stack: Vec<String>,
}

impl MsErr {
    pub fn new(code: &str, msg: impl Into<String>) -> Self {
        MsErr { code: code.to_string(), msg: msg.into(), line: None, stack: Vec::new() }
    }
    pub fn ty(msg: impl Into<String>) -> Self {
        Self::new("E_TYPE", msg)
    }
    pub fn idx(msg: impl Into<String>) -> Self {
        Self::new("E_INDEX", msg)
    }
    pub fn key(msg: impl Into<String>) -> Self {
        Self::new("E_KEY", msg)
    }
    pub fn null(msg: impl Into<String>) -> Self {
        Self::new("E_NULL", msg)
    }
    pub fn undef(msg: impl Into<String>) -> Self {
        Self::new("E_UNDEFINED", msg)
    }
    pub fn arity(msg: impl Into<String>) -> Self {
        Self::new("E_ARITY", msg)
    }
    pub fn recursion() -> Self {
        Self::new("E_RECURSION", "maximum recursion depth exceeded")
    }
}

impl fmt::Display for MsErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.msg)
    }
}

/// Control flow signals unwound out of statement execution.
pub enum Signal {
    Err(MsErr),
    Return(Value),
    Break,
    Continue,
}

pub type Res = Result<Value, Signal>;

pub fn err<T>(e: MsErr) -> Result<T, Signal> {
    Err(Signal::Err(e))
}

use crate::value::Value;
use crate::interp::Interp;

/// A user-defined function: params (with optional default exprs), body,
/// and the captured definition environment.
pub struct Closure {
    /// Binding name, filled in when the function is assigned (RefCell so an
    /// anonymous literal can be named at its assignment site).
    pub name: std::cell::RefCell<String>,
    pub params: Vec<(String, Option<crate::parser::Expr>)>,
    pub body: Vec<crate::parser::Stmt>,
    pub env: Rc<Env>,
    /// Captured env of the enclosing *function* (for `outer`), if any.
    pub outer_fn: Option<Rc<Env>>,
    /// Bytecode back-reference for VM-compiled closures:
    /// (program, proto index). None for tree-walked closures.
    pub bc: Option<(Rc<crate::bc::BcProgram>, usize)>,
}

/// Host-callable builtin. `selfstyle` intrinsics receive the object they
/// were invoked on ("abc".len -> len(self="abc")) as the `selfv` argument.
#[derive(Clone)]
pub struct Intrinsic {
    pub name: &'static str,
    pub params: &'static [&'static str],
    pub selfstyle: bool,
    pub f: fn(&mut Interp, Value, Vec<Value>) -> Res,
}

/// Trait for native (Rust) host objects exposed to MiniScript programs --
/// the Rust-native analogue of the Python bridge's module/widget objects.
pub trait HostObj {
    fn type_name(&self) -> &'static str {
        "python"
    }
    fn as_any(&self) -> &dyn std::any::Any;
    fn get_member(&self, interp: &mut Interp, name: &str) -> Res;
    fn set_member(&self, interp: &mut Interp, name: &str, v: Value) -> Result<(), Signal>;
    fn call(&self, interp: &mut Interp, args: Vec<Value>) -> Res;
    fn display(&self) -> String;
}

/// Lexical scope chain node.
pub struct Env {
    pub vars: RefCell<HashMap<String, Value>>,
    pub parent: Option<Rc<Env>>,
    /// True for function-local environments (the boundary `outer` stops at).
    pub fn_boundary: bool,
}

impl Env {
    pub fn new(parent: Option<Rc<Env>>, fn_boundary: bool) -> Rc<Env> {
        Rc::new(Env { vars: RefCell::new(HashMap::new()), parent, fn_boundary })
    }
    pub fn get(&self, name: &str) -> Option<Value> {
        if let Some(v) = self.vars.borrow().get(name) {
            return Some(v.clone());
        }
        let mut cur = self.parent.as_ref();
        while let Some(e) = cur {
            if let Some(v) = e.vars.borrow().get(name) {
                return Some(v.clone());
            }
            cur = e.parent.as_ref();
        }
        None
    }
    /// Assign in the *local* scope (MiniScript: assignment creates locals).
    pub fn set_local(&self, name: &str, v: Value) {
        self.vars.borrow_mut().insert(name.to_string(), v);
    }
}

pub struct Frame {
    pub env: Rc<Env>,
    pub self_val: Value,
}
