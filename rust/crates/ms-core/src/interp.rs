//! Tree-walking evaluator.  Ports the interpreter semantics: scope chain
//! reads with local assignment, auto-invoke rules, prototype-chain member
//! access, end-inclusive slicing, null-numeric arithmetic, compare chains,
//! and the `globals`/`locals`/`outer`/`self` scope names.

use crate::error::{err, Closure, Env, Frame, HostObj, MsErr, Res, Signal};
use crate::intrinsics;
use crate::parser::{Expr, Stmt};
use crate::value::*;
use indexmap::IndexMap;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Write;
use std::rc::Rc;

const MAX_DEPTH: u32 = 10000;

pub(crate) fn name_anonymous_func(v: &Value, name: &str) {
    if let Value::Func(f) = v {
        if f.name.borrow().is_empty() {
            *f.name.borrow_mut() = name.to_string();
        }
    }
}

fn stmt_line(s: &Stmt) -> u32 {
    match s {
        Stmt::ExprStmt(_, l)
        | Stmt::Return(_, l)
        | Stmt::Break(l)
        | Stmt::Continue(l)
        | Stmt::Assign { line: l, .. }
        | Stmt::AugAssign { line: l, .. }
        | Stmt::MultiAssign { line: l, .. }
        | Stmt::If { line: l, .. }
        | Stmt::FuncStmt { line: l, .. }
        | Stmt::Import { line: l, .. } => *l,
        Stmt::While { .. } | Stmt::For { .. } => 0,
    }
}

pub enum Ns {
    Globals,
    Locals(Rc<Env>),
    Outer(Option<Rc<Env>>),
}

pub struct Interp {
    pub globals: Rc<Env>,
    pub out: RefCell<Box<dyn Write>>,
    pub native_modules: HashMap<String, Value>,
    /// Type extensions: per-type member tables seeded by assigning to the
    /// type objects (``string.repeat = function(n) ...``).
    pub type_extensions: HashMap<String, HashMap<String, Value>>,
    pub rng: crate::mt19937::Mt19937,
    pub rng_seeded: bool,
    pub start: std::time::Instant,
    /// Line of the statement currently executing (for error reports).
    pub cur_line: Option<u32>,
    /// Source lines of the running program (for error snippets).
    pub source_lines: Vec<String>,
    /// Names of functions currently executing (Python-parity call stack).
    pub call_stack: Vec<String>,
    pub(crate) depth: u32,
    /// Optional self-reference so host code (ms-gui) can call back into the
    /// interpreter from inside an intrinsic (e.g. app.run()).
    pub self_rc: Option<Rc<RefCell<Interp>>>,
}

impl Interp {
    pub fn new() -> Rc<RefCell<Interp>> {
        let it = Interp {
            globals: Env::new(None, true),
            out: RefCell::new(Box::new(std::io::stdout())),
            native_modules: HashMap::new(),
            type_extensions: HashMap::new(),
            cur_line: None,
            source_lines: Vec::new(),
            call_stack: Vec::new(),
            rng: crate::mt19937::Mt19937::new(0),
            rng_seeded: false,
            start: std::time::Instant::now(),
            depth: 0,
            self_rc: None,
        };
        let rc = Rc::new(RefCell::new(it));
        rc.borrow_mut().self_rc = Some(rc.clone());
        intrinsics::install(&mut rc.borrow_mut());
        {
            let mut it = rc.borrow_mut();
            if let Some(ts) = intrinsics::by_name("toString") {
                for tn in ["number", "string", "list", "map"] {
                    it.type_extensions
                        .entry(tn.to_string())
                        .or_default()
                        .insert("toString".to_string(), Value::Intrinsic(ts.clone()));
                }
            }
        }
        rc
    }

    pub fn set_output(&mut self, w: Box<dyn Write>) {
        self.out = RefCell::new(w);
    }

    pub fn write_str(&mut self, s: &str) {
        let _ = self.out.borrow_mut().write_all(s.as_bytes());
        let _ = self.out.borrow_mut().flush();
    }

    pub fn run(&mut self, src: &str) -> Result<(), MsErr> {
        self.source_lines = src.lines().map(|s| s.to_string()).collect();
        let program = crate::parser::parse(src).map_err(|e| MsErr {
            code: "E_PARSE".into(),
            msg: e.msg,
            line: Some(e.line),
            stack: Vec::new(),
        })?;
        let mut frame = Frame { env: self.globals.clone(), self_val: Value::Null };
        match self.exec_block(&program, &mut frame) {
            Ok(_) => Ok(()),
            Err(Signal::Err(mut e)) => {
                if e.line.is_none() {
                    e.line = self.cur_line;
                }
                if e.stack.is_empty() {
                    e.stack = self.call_stack.clone();
                }
                Err(e)
            }
            Err(Signal::Return(_)) => Ok(()),
            Err(Signal::Break) | Err(Signal::Continue) => Err(MsErr::new(
                "E_FLOW",
                "'break' or 'continue' outside of a loop",
            )),
        }
    }

    /// Host entry point: call a function value with arguments.
    pub fn call_value(&mut self, f: &Value, args: Vec<Value>) -> Res {
        self.depth += 1;
        let r = self.call_value_inner(f, args, Value::Null);
        self.depth -= 1;
        r
    }

    pub(crate) fn call_value_inner(&mut self, f: &Value, args: Vec<Value>, selfv: Value) -> Res {
        match f {
            Value::Intrinsic(i) => (i.f)(self, Value::Null, args),
            Value::Func(c) => self.call_closure(c, args, selfv),
            Value::Foreign(h) => h.call(self, args),
            // Calling a non-function: 0 args -> itself, else error
            // (mirrors the Python interpreter's invoke()).
            v => {
                if args.is_empty() {
                    Ok(v.clone())
                } else if matches!(v, Value::Null) {
                    err(MsErr::null("Null Reference Exception: calling null"))
                } else {
                    err(MsErr::new(
                        "E_CALL",
                        "Too Many Arguments (value is not callable)",
                    ))
                }
            }
        }
    }

    fn call_closure(&mut self, c: &Closure, args: Vec<Value>, selfv: Value) -> Res {
        if self.depth > MAX_DEPTH {
            return err(MsErr::recursion());
        }
        if let Some((prog, idx)) = &c.bc {
            let prog = prog.clone();
            return crate::vm::call_bc_closure(self, c, prog, *idx, args, selfv);
        }
        if args.len() > c.params.len() {
            let cname = c.name.borrow().clone();
            let name = if cname.is_empty() {
                String::new()
            } else {
                format!(" {}", cname)
            };
            return err(MsErr::arity(format!(
                "Too Many Arguments to function{}: expected at most {}, got {}",
                name,
                c.params.len(),
                args.len()
            )));
        }
        self.depth += 1;
        self.call_stack.push(c.name.borrow().clone());
        let r = self.call_closure_inner(c, args, selfv);
        self.call_stack.pop();
        self.depth -= 1;
        r
    }

    fn call_closure_inner(&mut self, c: &Closure, args: Vec<Value>, selfv: Value) -> Res {
        let env = Env::new(Some(c.env.clone()), true);
        for (i, (pname, dflt)) in c.params.iter().enumerate() {
            let v = if i < args.len() {
                args[i].clone()
            } else {
                match dflt {
                    Some(d) => {
                        let mut fr = Frame { env: env.clone(), self_val: selfv.clone() };
                        self.eval(d, &mut fr)?
                    }
                    None => Value::Null,
                }
            };
            env.set_local(pname, v);
        }
        // self/outer are env vars reserved by convention
        env.set_local("self", selfv.clone());
        env.set_local(
            "__outerfn",
            match &c.outer_fn {
                Some(e) => Value::Foreign(Rc::new(OuterNs(e.clone()))),
                None => Value::Null,
            },
        );
        let mut frame = Frame { env, self_val: selfv };
        let r = self.exec_block(&c.body, &mut frame);
        match r {
            Ok(_) => Ok(Value::Null),
            Err(Signal::Return(v)) => Ok(v),
            Err(e @ Signal::Err(_)) => Err(e),
            Err(Signal::Break) | Err(Signal::Continue) => Ok(Value::Null),
        }
    }

    // ---- statements ----

    pub fn exec_block(&mut self, stmts: &[Stmt], frame: &mut Frame) -> Result<(), Signal> {
        for s in stmts {
            self.exec_stmt(s, frame)?;
        }
        Ok(())
    }

    fn exec_stmt(&mut self, s: &Stmt, frame: &mut Frame) -> Result<(), Signal> {
        let l = stmt_line(s);
        if l > 0 {
            self.cur_line = Some(l);
        }
        match s {
            Stmt::ExprStmt(e, _) => {
                self.eval(e, frame)?;
                Ok(())
            }
            Stmt::Assign { target, value, .. } => {
                let v = self.eval(value, frame)?;
                self.assign(target, v, frame)
            }
            Stmt::AugAssign { target, op, value, .. } => {
                let rhs = self.eval(value, frame)?;
                let old = match target {
                    Expr::Var { name, .. } => self.lookup(name, frame)?,
                    Expr::Member { obj, name, .. } => {
                        let o = self.eval(obj, frame)?;
                        self.member_read(&o, name)?
                    }
                    Expr::Index { obj, idx, .. } => {
                        let o = self.eval(obj, frame)?;
                        let i = self.eval(idx, frame)?;
                        self.get_index(&o, &i)?
                    }
                    _ => return err(MsErr::ty("invalid assignment target")),
                };
                let nv = self.binop(op, &old, &rhs, 0)?;
                self.assign(target, nv, frame)
            }
            Stmt::MultiAssign { targets, values, .. } => {
                if values.len() == 1 {
                    let v = self.eval(&values[0], frame)?;
                    let items = self.unpack_item(&v, targets.len())?;
                    for (t, item) in targets.iter().zip(items) {
                        self.assign(t, item, frame)?;
                    }
                } else {
                    let mut vals = Vec::with_capacity(values.len());
                    for e in values {
                        vals.push(self.eval(e, frame)?);
                    }
                    for (t, v) in targets.iter().zip(vals) {
                        if let (Expr::Var { name, .. }, fv @ Value::Func(_)) = (t, &v) {
                            name_anonymous_func(fv, name);
                        }
                        self.assign(t, v, frame)?;
                    }
                }
                Ok(())
            }
            Stmt::If { branches, else_body, .. } => {
                for (cond, body) in branches {
                    let c = self.eval(cond, frame)?;
                    if c.truth() {
                        return self.exec_block(body, frame);
                    }
                }
                self.exec_block(else_body, frame)
            }
            Stmt::While { cond, body, .. } => {
                loop {
                    let c = self.eval(cond, frame)?;
                    if !c.truth() {
                        break;
                    }
                    match self.exec_block(body, frame) {
                        Ok(()) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => continue,
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
            Stmt::For { vars, iter, body, .. } => {
                let itv = self.eval(iter, frame)?;
                let n = vars.len();
                let items = if n == 1 {
                    self.iter_items(&itv)?.into_iter().map(|v| vec![v]).collect::<Vec<Vec<Value>>>()
                } else {
                    self.iter_items_multi(&itv, n)?
                };
                for vals in items {
                    for (name, v) in vars.iter().zip(vals) {
                        frame.env.set_local(name, v);
                    }
                    match self.exec_block(body, frame) {
                        Ok(()) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => continue,
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
            Stmt::Return(e, _) => {
                let v = match e {
                    Some(e) => self.eval(e, frame)?,
                    None => Value::Null,
                };
                Err(Signal::Return(v))
            }
            Stmt::Break(_) => Err(Signal::Break),
            Stmt::Continue(_) => Err(Signal::Continue),
            Stmt::FuncStmt { name, func, .. } => {
                let f = self.eval(func, frame)?;
                name_anonymous_func(&f, name);
                frame.env.set_local(name, f);
                Ok(())
            }
            Stmt::Import { specs, .. } => {
                for (modname, alias) in specs {
                    let v = match self.native_modules.get(modname) {
                        Some(v) => v.clone(),
                        None => {
                            return err(MsErr::new(
                                "E_IMPORT",
                                format!("import: unknown module '{}'", modname),
                            ))
                        }
                    };
                    // __ms_init__ hook, mirroring the Python interpreter
                    if let Value::Foreign(o) = &v {
                        let init = o.get_member(self, "__ms_init__");
                        match init {
                            Ok(f @ (Value::Intrinsic(_) | Value::Func(_))) => {
                                self.call_value(&f, vec![])?;
                            }
                            _ => {}
                        }
                    }
                    frame.env.set_local(alias, v);
                }
                Ok(())
            }
        }
    }

    fn assign(&mut self, target: &Expr, v: Value, frame: &mut Frame) -> Result<(), Signal> {
        match target {
            Expr::Var { name, .. } => {
                match name.as_str() {
                    "globals" => return err(MsErr::new("E_ASSIGN", "cannot assign to reserved name 'globals'")),
                    "locals" | "outer" | "self" => {
                        return err(MsErr::new(
                            "E_ASSIGN",
                            format!("cannot assign to reserved name '{}'", name),
                        ))
                    }
                    _ => {}
                }
                name_anonymous_func(&v, name);
                frame.env.set_local(name, v);
                Ok(())
            }
            Expr::Member { obj, name, .. } => {
                let o = self.eval(obj, frame)?;
                self.set_member(&o, name, v)
            }
            Expr::Index { obj, idx, .. } => {
                let o = self.eval(obj, frame)?;
                let i = self.eval(idx, frame)?;
                self.set_index(&o, &i, v)
            }
            _ => err(MsErr::new("E_ASSIGN", "invalid assignment target")),
        }
    }

    pub(crate) fn unpack_item(&mut self, item: &Value, n: usize) -> Result<Vec<Value>, Signal> {
        let mut vals = if n <= 1 {
            vec![item.clone()]
        } else {
            match item {
                Value::List(l) => l.borrow().clone(),
                Value::Map(m) => {
                    let mb = m.borrow();
                    let has_kv = mb.contains_key(&Value::str("key"))
                        && mb.contains_key(&Value::str("value"));
                    if has_kv {
                        vec![
                            mb.get(&Value::str("key")).unwrap().clone(),
                            mb.get(&Value::str("value")).unwrap().clone(),
                        ]
                    } else {
                        mb.values().cloned().collect()
                    }
                }
                v => vec![v.clone()],
            }
        };
        if vals.len() >= n {
            vals.truncate(n);
        } else {
            vals.resize(n, Value::Null);
        }
        Ok(vals)
    }

    pub(crate) fn iter_items_multi(&mut self, it: &Value, n: usize) -> Result<Vec<Vec<Value>>, Signal> {
        match it {
            Value::Map(m) => Ok(m
                .borrow()
                .iter()
                .map(|(k, v)| {
                    let mut tup = vec![k.clone(), v.clone()];
                    if tup.len() >= n {
                        tup.truncate(n);
                    } else {
                        tup.resize(n, Value::Null);
                    }
                    tup
                })
                .collect()),
            Value::List(l) => {
                let items = l.borrow().clone();
                let mut out = Vec::with_capacity(items.len());
                for item in &items {
                    out.push(self.unpack_item(item, n)?);
                }
                Ok(out)
            }
            Value::Str(s) => Ok(s
                .chars()
                .map(|c| {
                    let mut tup = vec![Value::str(c.to_string())];
                    tup.resize(n, Value::Null);
                    tup
                })
                .collect()),
            Value::Null => Ok(vec![]),
            v => err(MsErr::ty(format!(
                "cannot iterate over {}",
                crate::format::type_name(v)
            ))),
        }
    }

    pub(crate) fn iter_items(&mut self, it: &Value) -> Result<Vec<Value>, Signal> {
        match it {
            Value::List(l) => Ok(l.borrow().clone()),
            Value::Str(s) => Ok(s.chars().map(|c| Value::str(c.to_string())).collect()),
            Value::Map(m) => Ok(m
                .borrow()
                .iter()
                .map(|(k, v)| Value::int_map(vec![("key", k.clone()), ("value", v.clone())]))
                .collect()),
            Value::Null => Ok(vec![]),
            v => err(MsErr::ty(format!(
                "cannot iterate over {}",
                crate::format::type_name(v)
            ))),
        }
    }

    // ---- expressions ----

    pub fn eval(&mut self, e: &Expr, frame: &mut Frame) -> Res {
        if self.depth > MAX_DEPTH {
            return err(MsErr::recursion());
        }
        match e {
            Expr::Null => Ok(Value::Null),
            Expr::Num(f) => Ok(Value::Num(*f)),
            Expr::Str(s) => Ok(Value::str(s.clone())),
            Expr::Bool(b) => Ok(Value::Num(if *b { 1.0 } else { 0.0 })),
            Expr::Var { name, .. } => {
                let v = self.lookup(name, frame)?;
                // auto-invoke bare function reads
                match v {
                    Value::Func(_) | Value::Intrinsic(_) => self.call_value(&v, vec![]),
                    other => Ok(other),
                }
            }
            Expr::FuncRef { operand, .. } => self.eval_ref(operand, frame),
            Expr::ListLit(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(self.eval(it, frame)?);
                }
                Ok(Value::list(out))
            }
            Expr::MapLit(pairs) => {
                let mut m = IndexMap::new();
                for (k, v) in pairs {
                    let kv = self.eval(k, frame)?;
                    let vv = self.eval(v, frame)?;
                    m.insert(kv, vv);
                }
                Ok(Value::map(m))
            }
            Expr::FuncLit { params, body, .. } => {
                let outer_fn = self.enclosing_fn_env(frame);
                Ok(Value::Func(Rc::new(Closure {
                    name: std::cell::RefCell::new(String::new()),
                    params: params.clone(),
                    body: body.clone(),
                    env: frame.env.clone(),
                    outer_fn,
                    bc: None,
                })))
            }
            Expr::Index { obj, idx, .. } => {
                let o = self.eval(obj, frame)?;
                let i = self.eval(idx, frame)?;
                self.get_index(&o, &i)
            }
            Expr::Slice { obj, from, to, .. } => {
                let o = self.eval(obj, frame)?;
                let f = match from {
                    Some(x) => self.eval(x, frame)?,
                    None => Value::Null,
                };
                let t = match to {
                    Some(x) => self.eval(x, frame)?,
                    None => Value::Null,
                };
                self.slice(&o, &f, &t)
            }
            Expr::Member { obj, name, .. } => {
                let o = self.eval(obj, frame)?;
                self.member_auto(&o, name)
            }
            Expr::Call { callee, args, .. } => {
                // callee evaluated WITHOUT auto-invoke
                let mut selfv = Value::Null;
                let f = match callee.as_ref() {
                    Expr::Member { obj, name, .. } => {
                        let o = self.eval(obj, frame)?;
                        let f = self.member_read(&o, name)?;
                        selfv = o;
                        f
                    }
                    Expr::Index { obj, idx, .. } => {
                        let o = self.eval(obj, frame)?;
                        let i = self.eval(idx, frame)?;
                        let f = self.get_index(&o, &i)?;
                        selfv = o;
                        f
                    }
                    other => self.eval_no_auto(other, frame)?,
                };
                let mut argv = Vec::with_capacity(args.len());
                for a in args {
                    argv.push(self.eval(a, frame)?);
                }
                match &f {
                    Value::Func(_) => {
                        // depth is tracked once per call in call_closure
                        let r = self.call_value_inner(&f, argv, selfv);
                        r
                    }
                    Value::Intrinsic(i) => {
                        if i.selfstyle && !matches!(selfv, Value::Null) {
                            (i.f)(self, selfv, argv)
                        } else {
                            (i.f)(self, Value::Null, argv)
                        }
                    }
                    _ => self.call_value(&f, argv),
                }
            }
            Expr::BinOp { op, l, r, .. } => {
                let a = self.eval(l, frame)?;
                if *op == "and" {
                    if a.prob() == 0.0 {
                        return Ok(Value::Num(0.0));
                    }
                    let b = self.eval(r, frame)?;
                    return Ok(ms_and(&a, b));
                }
                if *op == "or" {
                    if a.truly() {
                        return Ok(Value::Num(1.0));
                    }
                    let b = self.eval(r, frame)?;
                    return Ok(ms_or(&a, b));
                }
                let b = self.eval(r, frame)?;
                self.binop(op, &a, &b, 0)
            }
            Expr::UnaryNeg(x) => {
                let v = self.eval(x, frame)?;
                match v {
                    Value::Num(n) => Ok(Value::Num(-n)),
                    Value::Null => Ok(Value::Num(0.0)),
                    v => err(MsErr::ty(format!(
                        "Type Error: expected a number in unary minus, got {}",
                        crate::format::type_name(&v)
                    ))),
                }
            }
            Expr::Not(x) => {
                let v = self.eval(x, frame)?;
                Ok(ms_not(&v))
            }
            Expr::CompareChain { first, ops, .. } => {
                let mut prev = self.eval(first, frame)?;
                let mut result: Option<f64> = None;
                for (i, (op, rexpr)) in ops.iter().enumerate() {
                    let nxt = self.eval(rexpr, frame)?;
                    let c = self.compare_op(op, &prev, &nxt)?;
                    let cnum = match c {
                        Value::Num(n) => Some(n),
                        _ => None,
                    };
                    if i == 0 {
                        result = cnum;
                    } else {
                        let a = result.unwrap_or(0.0);
                        let b = cnum.unwrap_or(0.0);
                        result = Some(a * b);
                    }
                    prev = nxt;
                }
                Ok(result.map(Value::Num).unwrap_or(Value::Null))
            }
            Expr::IsA { x, tt, .. } => {
                let xv = self.eval(x, frame)?;
                let tv = self.eval(tt, frame)?;
                Ok(Value::Num(self.isa(&xv, &tv) as i64 as f64))
            }
            Expr::New { parent, .. } => {
                let p = self.eval(parent, frame)?;
                match p {
                    Value::Map(_) => {
                        let mut m = IndexMap::new();
                        m.insert(Value::str("__isa"), p);
                        Ok(Value::map(m))
                    }
                    v => err(MsErr::ty(format!(
                        "new: parent must be a map, got {}",
                        crate::format::type_name(&v)
                    ))),
                }
            }
        }
    }

    fn eval_no_auto(&mut self, e: &Expr, frame: &mut Frame) -> Res {
        match e {
            Expr::Var { .. } | Expr::FuncRef { .. } => self.eval_ref(e, frame),
            other => self.eval(other, frame),
        }
    }

    /// Evaluate a node for use as a callable, without auto-invoke
    /// (mirrors the Python interpreter's ``eval_ref``).
    fn eval_ref(&mut self, e: &Expr, frame: &mut Frame) -> Res {
        match e {
            Expr::Var { name, .. } => self.lookup(name, frame),
            Expr::Member { obj, name, .. } => {
                let o = self.eval(obj, frame)?;
                self.member_read(&o, name)
            }
            Expr::Index { obj, idx, .. } => {
                let o = self.eval(obj, frame)?;
                let i = self.eval(idx, frame)?;
                self.get_index(&o, &i)
            }
            Expr::FuncRef { operand, .. } => self.eval_ref(operand, frame),
            other => self.eval(other, frame),
        }
    }

    fn enclosing_fn_env(&self, frame: &Frame) -> Option<Rc<Env>> {
        // The defining env is frame.env (a function-local env when inside a
        // function); `outer` walks to the parent fn boundary.
        Some(frame.env.clone())
    }

    pub(crate) fn lookup(&mut self, name: &str, frame: &Frame) -> Res {
        match name {
            "globals" => Ok(Value::Foreign(Rc::new(GlobalsNs))),
            "locals" => Ok(Value::Foreign(Rc::new(LocalsNs(frame.env.clone())))),
            "outer" => {
                // walk out of the current function env to its parent fn env
                let mut cur = frame.env.clone();
                while let Some(p) = cur.parent.clone() {
                    if cur.fn_boundary {
                        return Ok(Value::Foreign(Rc::new(OuterNs(p))));
                    }
                    cur = p;
                }
                Ok(Value::Null)
            }
            "self" => Ok(frame.self_val.clone()),
            _ => match frame.env.get(name) {
                Some(v) => Ok(v),
                None => err(MsErr::undef(format!("Undefined identifier: {}", name))),
            },
        }
    }

    // ---- member / index access ----

    fn type_ext(&self, t: &str, name: &str) -> Option<Value> {
        self.type_extensions
            .get(t)
            .and_then(|m| m.get(name).cloned())
    }

    pub fn member_read(&mut self, o: &Value, name: &str) -> Res {
        match o {
            Value::Map(m) => {
                let v = map_lookup(m, &Value::str(name))?;
                if let Some(v) = v {
                    return Ok(v);
                }
                if let Some(v) = self.type_ext("map", name) {
                    return Ok(v);
                }
                if let Some(i) = intrinsics::map_method(name) {
                    return Ok(Value::Intrinsic(i));
                }
                if name == "__isa" {
                    return Ok(Value::Null);
                }
                err(MsErr::key(format!("Key Error: '{}' not found", name)))
            }
            Value::List(_) => {
                if let Some(v) = self.type_ext("list", name) {
                    return Ok(v);
                }
                match intrinsics::list_method(name) {
                    Some(i) => Ok(Value::Intrinsic(i)),
                    None => err(MsErr::key(format!("Key Error: '{}' not found in list", name))),
                }
            }
            Value::Str(_) => {
                if let Some(v) = self.type_ext("string", name) {
                    return Ok(v);
                }
                match intrinsics::string_method(name) {
                    Some(i) => Ok(Value::Intrinsic(i)),
                    None => err(MsErr::key(format!("Key Error: '{}' not found in string", name))),
                }
            }
            Value::Num(_) => {
                if let Some(v) = self.type_ext("number", name) {
                    return Ok(v);
                }
                if name == "toString" {
                    return Ok(Value::Intrinsic(intrinsics::by_name("toString").unwrap()));
                }
                err(MsErr::key(format!("Key Error: '{}' not found in number", name)))
            }
            Value::Type(t) => {
                if let Some(v) = self.type_ext(t, name) {
                    return Ok(v);
                }
                err(MsErr::key(format!(
                    "Key Error: '{}' not found on type {}",
                    name, t
                )))
            }
            Value::Foreign(h) => h.get_member(self, name),
            Value::Null => err(MsErr::null(
                "Null Reference Exception: can't access member of null",
            )),
            _ => err(MsErr::key(format!("Key Error: '{}' not found", name))),
        }
    }

    /// Member read with auto-invoke of zero-arg functions (the `_ev_member`
    /// path).
    pub fn member_auto(&mut self, o: &Value, name: &str) -> Res {
        let v = self.member_read(o, name)?;
        match v {
            Value::Intrinsic(i) => {
                if i.selfstyle {
                    (i.f)(self, o.clone(), vec![])
                } else {
                    (i.f)(self, Value::Null, vec![])
                }
            }
            Value::Func(_) => self.call_value(&v, vec![]),
            other => Ok(other),
        }
    }

    pub fn set_member(&mut self, o: &Value, name: &str, v: Value) -> Result<(), Signal> {
        match o {
            Value::Type(t) => {
                self.type_extensions
                    .entry(t.to_string())
                    .or_default()
                    .insert(name.to_string(), v);
                Ok(())
            }
            Value::Map(m) => {
                m.borrow_mut().insert(Value::str(name), v);
                Ok(())
            }
            Value::Foreign(h) => h.set_member(self, name, v),
            Value::Null => err(MsErr::null(
                "Null Reference Exception: can't access member of null",
            )),
            _ => err(MsErr::ty(format!("cannot set member '{}' on {}", name,
                crate::format::type_name(o)))),
        }
    }

    pub fn get_index(&mut self, o: &Value, i: &Value) -> Res {
        match o {
            Value::List(l) => {
                let n = l.borrow().len();
                let mut idx = self.as_index(i)?;
                if idx < 0 {
                    idx += n as i64;
                }
                if idx < 0 || idx >= n as i64 {
                    return err(MsErr::idx(format!(
                        "Index Error (list index {} out of range; length {})",
                        i.display(), n
                    )));
                }
                Ok(l.borrow()[idx as usize].clone())
            }
            Value::Str(s) => {
                let chars: Vec<char> = s.chars().collect();
                let n = chars.len();
                let mut idx = self.as_index(i)?;
                if idx < 0 {
                    idx += n as i64;
                }
                if idx < 0 || idx >= n as i64 {
                    return err(MsErr::idx(format!(
                        "Index Error (string index {} out of range; length {})",
                        i.display(), n
                    )));
                }
                Ok(Value::str(chars[idx as usize].to_string()))
            }
            Value::Map(m) => {
                let key = self.key_value(i);
                match map_lookup(m, &key)? {
                    Some(v) => Ok(v),
                    None => err(MsErr::key(format!(
                        "Key Error: {} not found",
                        crate::format::code_form(i, 1)
                    ))),
                }
            }
            Value::Null => err(MsErr::null(
                "Null Reference Exception: can't index into null",
            )),
            Value::Foreign(h) => {
                // host object: treat index as member lookup by name
                match i {
                    Value::Str(s) => h.get_member(self, s),
                    _ => h.get_member(self, &i.display()),
                }
            }
            _ => err(MsErr::idx(format!(
                "Index Error: cannot index into {}",
                crate::format::type_name(o)
            ))),
        }
    }

    pub fn set_index(&mut self, o: &Value, i: &Value, v: Value) -> Result<(), Signal> {
        match o {
            Value::List(l) => {
                let n = l.borrow().len();
                let mut idx = self.as_index(i)?;
                if idx < 0 {
                    idx += n as i64;
                }
                if idx < 0 || idx >= n as i64 {
                    return err(MsErr::idx(format!(
                        "Index Error (list index {} out of range)",
                        i.display()
                    )));
                }
                l.borrow_mut()[idx as usize] = v;
                Ok(())
            }
            Value::Map(m) => {
                let key = self.key_value(i);
                m.borrow_mut().insert(key, v);
                Ok(())
            }
            Value::Null => err(MsErr::null(
                "Null Reference Exception: can't index into null",
            )),
            _ => err(MsErr::idx("Index Error: cannot index-assign")),
        }
    }

    fn key_value(&mut self, i: &Value) -> Value {
        i.clone()
    }

    fn as_index(&mut self, v: &Value) -> Result<i64, Signal> {
        match v {
            Value::Num(n) => Ok(*n as i64),
            Value::Null => Ok(0),
            v => err(MsErr::ty(format!(
                "expected a number in index, got {}",
                crate::format::type_name(v)
            ))),
        }
    }

    // ---- operators ----

    pub fn binop(&mut self, op: &str, a: &Value, b: &Value, _line: u32) -> Res {
        match op {
            "+" => self.op_add(a, b),
            "-" => Ok(op_sub(a, b)),
            "*" => Ok(op_mul(a, b)),
            "/" => Ok(op_div(a, b)),
            "%" => Ok(op_mod(a, b)),
            "^" => Ok(op_pow(a, b)),
            _ => err(MsErr::ty(format!("unknown operator {}", op))),
        }
    }

    fn op_add(&mut self, a: &Value, b: &Value) -> Res {
        if a.is_num() && b.is_num() {
            return Ok(Value::Num(a.as_num() + b.as_num()));
        }
        if matches!(a, Value::Str(_)) || matches!(b, Value::Str(_)) {
            if matches!(a, Value::Null) {
                return Ok(b.clone());
            }
            if matches!(b, Value::Null) {
                return Ok(a.clone());
            }
            return Ok(Value::str(format!("{}{}", a.display(), b.display())));
        }
        if let (Value::List(x), Value::List(y)) = (a, b) {
            let mut r = x.borrow().clone();
            r.extend(y.borrow().iter().cloned());
            return Ok(Value::list(r));
        }
        if let (Value::Map(x), Value::Map(y)) = (a, b) {
            let mut r = x.borrow().clone();
            for (k, v) in y.borrow().iter() {
                r.insert(k.clone(), v.clone());
            }
            return Ok(Value::map(r));
        }
        if matches!(a, Value::Null) && b.is_num() {
            return Ok(b.clone());
        }
        if matches!(b, Value::Null) && a.is_num() {
            return Ok(a.clone());
        }
        Ok(Value::Null)
    }

    pub fn compare_op(&mut self, op: &str, a: &Value, b: &Value) -> Res {
        match op {
            "==" => Ok(Value::Num(ms_eq(a, b) as i64 as f64)),
            "!=" => Ok(Value::Num((!ms_eq(a, b)) as i64 as f64)),
            "isa" => Ok(Value::Num(self.isa(a, b) as i64 as f64)),
            _ => match ms_cmp(a, b) {
                None => Ok(Value::Null),
                Some(ord) => {
                    let r = match op {
                        "<" => ord == Ordering::Less,
                        ">" => ord == Ordering::Greater,
                        "<=" => ord != Ordering::Greater,
                        ">=" => ord != Ordering::Less,
                        _ => false,
                    };
                    Ok(Value::Num(r as i64 as f64))
                }
            },
        }
    }

    fn isa(&mut self, x: &Value, tt: &Value) -> bool {
        match tt {
            Value::Null => matches!(x, Value::Null),
            Value::Type(t) => match *t {
                "number" => x.is_num(),
                "string" => matches!(x, Value::Str(_)),
                "list" => matches!(x, Value::List(_)),
                "map" => matches!(x, Value::Map(_)),
                "function" | "funcRef" => matches!(
                    x,
                    Value::Func(_) | Value::Intrinsic(_) | Value::Foreign(_)
                ),
                _ => false,
            },
            Value::Map(_) => {
                let m = match x {
                    Value::Map(m) => m,
                    _ => return false,
                };
                let mut cur = m.clone();
                let mut depth = 0;
                loop {
                    if Rc::ptr_eq(&cur, &tt_map_ptr(tt)) {
                        return true;
                    }
                    let parent = cur.borrow().get(&Value::str("__isa")).cloned();
                    match parent {
                        Some(Value::Map(p)) => {
                            cur = p;
                            depth += 1;
                            if depth > 100 {
                                return false;
                            }
                        }
                        _ => return false,
                    }
                }
            }
            _ => false,
        }
    }

    // ---- slice ----

    pub fn slice(&mut self, o: &Value, f: &Value, t: &Value) -> Res {
        let n;
        match o {
            Value::List(l) => n = l.borrow().len(),
            Value::Str(s) => n = s.chars().count(),
            v => {
                return err(MsErr::ty(format!(
                    "cannot slice {}",
                    crate::format::type_name(v)
                )))
            }
        }
        let mut fv = match f {
            Value::Null => 0i64,
            Value::Num(x) => *x as i64,
            _ => 0,
        };
        if fv < 0 {
            fv += n as i64;
        }
        fv = fv.clamp(0, n as i64);
        let mut tv = match t {
            Value::Null => n as i64 - 1,
            Value::Num(x) => *x as i64,
            _ => n as i64 - 1,
        };
        if tv < 0 {
            tv += n as i64;
        }
        if tv >= n as i64 {
            tv = n as i64 - 1;
        }
        match o {
            Value::List(l) => {
                let mut out = Vec::new();
                if fv < n as i64 && tv >= fv && tv >= 0 {
                    out.extend(
                        l.borrow()[fv as usize..=(tv as usize).min((n - 1) as usize)]
                            .iter()
                            .cloned(),
                    );
                }
                Ok(Value::list(out))
            }
            Value::Str(s) => {
                if fv >= n as i64 || tv < fv || tv < 0 {
                    return Ok(Value::str(""));
                }
                let chars: Vec<char> = s.chars().collect();
                let sub: String = chars[fv as usize..=(tv as usize)].iter().collect();
                Ok(Value::str(sub))
            }
            _ => unreachable!(),
        }
    }
}

// ---- standalone numeric/string operator ports (from the prelude) ----

pub fn op_sub(a: &Value, b: &Value) -> Value {
    if a.is_num() && b.is_num() {
        return Value::Num(a.as_num() - b.as_num());
    }
    if let Value::Str(s) = a {
        if matches!(b, Value::Null) {
            return a.clone();
        }
        let sb = match b {
            Value::Str(x) => x.as_ref().clone(),
            v => v.display(),
        };
        if s.ends_with(&sb) {
            return Value::str(&s[..s.len() - sb.len()]);
        }
        return a.clone();
    }
    if matches!(a, Value::Null) && b.is_num() {
        return Value::Num(-b.as_num());
    }
    if matches!(b, Value::Null) && a.is_num() {
        return a.clone();
    }
    Value::Null
}

fn replicate_str(s: &str, factor: f64) -> Value {
    if factor.is_nan() || factor.is_infinite() {
        return Value::Null;
    }
    if factor <= 0.0 {
        return Value::str("");
    }
    let repeats = factor as usize;
    let chars: Vec<char> = s.chars().collect();
    let extra = ((chars.len() as f64) * (factor - repeats as f64)) as usize;
    let mut out = String::new();
    for _ in 0..repeats {
        out.push_str(s);
    }
    for c in chars.iter().take(extra.min(chars.len())) {
        out.push(*c);
    }
    Value::str(out)
}

fn replicate_list(lst: &Vec<Value>, factor: f64) -> Value {
    if factor.is_nan() || factor.is_infinite() {
        return Value::Null;
    }
    if factor <= 0.0 || lst.is_empty() {
        return Value::list(vec![]);
    }
    let count = (lst.len() as f64 * factor) as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(lst[i % lst.len()].clone());
    }
    Value::list(out)
}

pub fn op_mul(a: &Value, b: &Value) -> Value {
    if a.is_num() && b.is_num() {
        return Value::Num(a.as_num() * b.as_num());
    }
    if let Value::Str(s) = a {
        if !b.is_num() {
            return Value::Null;
        }
        return replicate_str(s, b.as_num());
    }
    if let Value::List(l) = a {
        if !b.is_num() {
            return Value::Null;
        }
        return replicate_list(&l.borrow(), b.as_num());
    }
    Value::Null
}

pub fn op_div(a: &Value, b: &Value) -> Value {
    if a.is_num() && b.is_num() {
        let y = b.as_num();
        if y == 0.0 {
            let x = a.as_num();
            return Value::Num(if x > 0.0 {
                f64::INFINITY
            } else if x < 0.0 {
                f64::NEG_INFINITY
            } else {
                f64::NAN
            });
        }
        return Value::Num(a.as_num() / y);
    }
    if let Value::Str(s) = a {
        if !b.is_num() {
            return Value::Null;
        }
        let d = b.as_num();
        if d == 0.0 {
            return Value::Null;
        }
        return replicate_str(s, 1.0 / d);
    }
    if let Value::List(l) = a {
        if !b.is_num() {
            return Value::Null;
        }
        let d = b.as_num();
        if d == 0.0 {
            return Value::Null;
        }
        return replicate_list(&l.borrow(), 1.0 / d);
    }
    Value::Null
}

pub fn op_mod(a: &Value, b: &Value) -> Value {
    if a.is_num() && b.is_num() {
        let y = b.as_num();
        if y == 0.0 {
            return Value::Num(f64::NAN);
        }
        return Value::Num(a.as_num() % y);
    }
    Value::Null
}

pub fn op_pow(a: &Value, b: &Value) -> Value {
    if a.is_num() && b.is_num() {
        return Value::Num(a.as_num().powf(b.as_num()));
    }
    Value::Null
}

/// Prototype-chain map lookup: walks `__isa` parents (max depth 100).
pub fn map_lookup(m: &Rc<RefCell<IndexMap<Value, Value>>>, key: &Value) -> Result<Option<Value>, Signal> {
    let mut cur = m.clone();
    let mut depth = 0;
    loop {
        if let Some(v) = cur.borrow().get(key) {
            return Ok(Some(v.clone()));
        }
        let parent = cur.borrow().get(&Value::str("__isa")).cloned();
        match parent {
            Some(Value::Map(p)) => {
                cur = p;
                depth += 1;
                if depth > 100 {
                    return err(MsErr::ty("__isa depth exceeded (reference loop?)"));
                }
            }
            _ => return Ok(None),
        }
    }
}

fn tt_map_ptr(v: &Value) -> Rc<RefCell<IndexMap<Value, Value>>> {
    match v {
        Value::Map(m) => m.clone(),
        _ => unreachable!(),
    }
}

// ---- namespace host objects for globals/locals/outer ----

pub struct GlobalsNs;

impl HostObj for GlobalsNs {
    fn type_name(&self) -> &'static str {
        "namespace"
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn get_member(&self, interp: &mut Interp, name: &str) -> Res {
        match interp.globals.get(name) {
            Some(v) => Ok(v),
            None => Ok(Value::Null),
        }
    }
    fn set_member(&self, interp: &mut Interp, name: &str, v: Value) -> Result<(), Signal> {
        interp.globals.set_local(name, v);
        Ok(())
    }
    fn call(&self, _interp: &mut Interp, _args: Vec<Value>) -> Res {
        Ok(Value::Null)
    }
    fn display(&self) -> String {
        "<globals>".to_string()
    }
}

pub struct LocalsNs(pub Rc<Env>);

impl HostObj for LocalsNs {
    fn type_name(&self) -> &'static str {
        "namespace"
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn get_member(&self, _interp: &mut Interp, name: &str) -> Res {
        match self.0.vars.borrow().get(name) {
            Some(v) => Ok(v.clone()),
            None => Ok(Value::Null),
        }
    }
    fn set_member(&self, _interp: &mut Interp, name: &str, v: Value) -> Result<(), Signal> {
        self.0.set_local(name, v);
        Ok(())
    }
    fn call(&self, _interp: &mut Interp, _args: Vec<Value>) -> Res {
        Ok(Value::Null)
    }
    fn display(&self) -> String {
        "<locals>".to_string()
    }
}

pub(crate) struct OuterNs(pub Rc<Env>);

impl HostObj for OuterNs {
    fn type_name(&self) -> &'static str {
        "namespace"
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn get_member(&self, _interp: &mut Interp, name: &str) -> Res {
        // read through the outer namespace; unresolved reads as null
        match self.0.get(name) {
            Some(v) => Ok(v),
            None => Ok(Value::Null),
        }
    }
    fn set_member(&self, _interp: &mut Interp, name: &str, v: Value) -> Result<(), Signal> {
        // assign into the nearest fn-boundary env in the captured chain
        let mut cur = Some(self.0.clone());
        while let Some(e) = cur {
            if e.fn_boundary {
                e.set_local(name, v);
                return Ok(());
            }
            cur = e.parent.clone();
        }
        self.0.set_local(name, v);
        Ok(())
    }
    fn call(&self, _interp: &mut Interp, _args: Vec<Value>) -> Res {
        Ok(Value::Null)
    }
    fn display(&self) -> String {
        "<outer>".to_string()
    }
}
