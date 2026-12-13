//! Stack-machine VM executing [`crate::bc`] programs. Semantics mirror the
//! tree-walking interpreter exactly: it reuses `Interp`'s helpers for
//! lookup, member/index access, operators, iteration and calling, and VM
//! closures are plain `Value::Func`s (with a `bc` back-reference) so host
//! callbacks (ms-gui) and intrinsics interoperate unchanged.

use crate::bc::{binop_str, BcProgram, Instr};
use crate::compile;
use crate::error::{err, Closure, Env, Frame, MsErr, Res, Signal};
use crate::interp::{name_anonymous_func, Interp, OuterNs};
use crate::parser;
use crate::value::*;
use indexmap::IndexMap;
use std::cell::RefCell;
use std::rc::Rc;

struct IterState {
    items: Vec<Vec<Value>>,
    pos: usize,
    vars: Vec<String>,
}

/// Parse + compile + execute MiniScript source on the VM.
pub fn run_vm(interp: &mut Interp, src: &str) -> Result<(), MsErr> {
    let program = parser::parse(src).map_err(|e| MsErr {
        code: "E_PARSE".into(),
        msg: e.msg,
        line: Some(e.line),
        stack: Vec::new(),
    })?;
    let prog = compile::compile(&program).map_err(|e| MsErr {
        code: e.code.clone(),
        msg: e.msg.clone(),
        line: if e.line > 0 { Some(e.line) } else { None },
        stack: Vec::new(),
    })?;
    run_bytecode(interp, prog)
}

/// Parse + compile MiniScript source to serialized bytecode (.msb bytes).
pub fn compile_source(src: &str) -> Result<Vec<u8>, MsErr> {
    let program = parser::parse(src).map_err(|e| MsErr {
        code: "E_PARSE".into(),
        msg: e.msg,
        line: Some(e.line),
        stack: Vec::new(),
    })?;
    let prog = compile::compile(&program).map_err(|e| MsErr {
        code: e.code.clone(),
        msg: e.msg.clone(),
        line: if e.line > 0 { Some(e.line) } else { None },
        stack: Vec::new(),
    })?;
    Ok(prog.to_bytes())
}

/// Execute a compiled program (proto 0 = top-level body).
pub fn run_bytecode(interp: &mut Interp, prog: BcProgram) -> Result<(), MsErr> {
    let prog = Rc::new(prog);
    let env = interp.globals.clone();
    let mut stack = Vec::new();
    let mut iters = Vec::new();
    let r = exec_proto(interp, &prog, 0, &env, &Value::Null, &mut stack, &mut iters);
    match r {
        Ok(_) => Ok(()),
        Err(Signal::Err(mut e)) => {
            if e.line.is_none() {
                e.line = interp.cur_line;
            }
            if e.stack.is_empty() {
                e.stack = interp.call_stack.clone();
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

/// Call a VM-backed closure (dispatched from `Interp::call_closure`).
/// The recursion-depth guard and arity message replicate call_closure's
/// tree-walker behaviour, using the proto's parameter list.
pub(crate) fn call_bc_closure(
    interp: &mut Interp,
    c: &Closure,
    prog: Rc<BcProgram>,
    idx: usize,
    args: Vec<Value>,
    selfv: Value,
) -> Res {
    let proto = &prog.funcs[idx];
    if args.len() > proto.params.len() {
        let cname = c.name.borrow().clone();
        let name = if cname.is_empty() { String::new() } else { format!(" {}", cname) };
        return err(MsErr::arity(format!(
            "Too Many Arguments to function{}: expected at most {}, got {}",
            name,
            proto.params.len(),
            args.len()
        )));
    }
    let env = Env::new(Some(c.env.clone()), true);
    for (i, (pname, dflt)) in proto.params.iter().enumerate() {
        let v = if i < args.len() {
            args[i].clone()
        } else {
            match dflt {
                Some(t) => {
                    let mut ts = Vec::new();
                    let mut ti = Vec::new();
                    match exec_proto(interp, &prog, *t as usize, &env, &selfv, &mut ts, &mut ti) {
                        Ok(v) => v,
                        Err(Signal::Return(v)) => v,
                        Err(e @ Signal::Err(_)) => return Err(e),
                        Err(_) => Value::Null,
                    }
                }
                None => Value::Null,
            }
        };
        env.set_local(pname, v);
    }
    env.set_local("self", selfv.clone());
    env.set_local(
        "__outerfn",
        match &c.outer_fn {
            Some(e) => Value::Foreign(Rc::new(OuterNs(e.clone()))),
            None => Value::Null,
        },
    );
    interp.depth += 1;
    interp.call_stack.push(c.name.borrow().clone());
    let mut stack = Vec::new();
    let mut iters = Vec::new();
    let r = exec_proto(interp, &prog, idx, &env, &selfv, &mut stack, &mut iters);
    interp.call_stack.pop();
    interp.depth -= 1;
    match r {
        Ok(v) => Ok(v),
        Err(Signal::Return(v)) => Ok(v),
        Err(e @ Signal::Err(_)) => Err(e),
        Err(Signal::Break) | Err(Signal::Continue) => Ok(Value::Null),
    }
}

fn exec_proto(
    interp: &mut Interp,
    prog: &Rc<BcProgram>,
    idx: usize,
    env: &Rc<Env>,
    self_val: &Value,
    stack: &mut Vec<Value>,
    iters: &mut Vec<IterState>,
) -> Res {
    let f = &prog.funcs[idx];
    let code = &f.code;
    let consts = &f.consts;
    // Borrowed const-name access: no allocation on the hot path.
    let name_of = |i: u32| -> &str {
        match consts.get(i as usize) {
            Some(Value::Str(s)) => s.as_str(),
            _ => "",
        }
    };
    let mut ip: usize = 0;
    loop {
        let instr = match code.get(ip) {
            Some(i) => i,
            None => return Ok(Value::Null),
        };
        match instr {
            Instr::Const(i) => stack.push(consts[*i as usize].clone()),
            Instr::Null => stack.push(Value::Null),
            Instr::Pop => {
                stack.pop();
            }
            Instr::LoadVar(i) => {
                let name = name_of(*i);
                match name {
                    "globals" | "locals" | "outer" | "self" => {
                        let fr = Frame { env: env.clone(), self_val: self_val.clone() };
                        let v = interp.lookup(name, &fr)?;
                        stack.push(v);
                    }
                    _ => match env.get(name) {
                        Some(v) => stack.push(v),
                        None => {
                            return err(MsErr::undef(format!(
                                "Undefined identifier: {}",
                                name
                            )))
                        }
                    },
                }
            }
            Instr::LoadVarAuto(i) => {
                let name = name_of(*i);
                let v = match name {
                    "globals" | "locals" | "outer" | "self" => {
                        let fr = Frame { env: env.clone(), self_val: self_val.clone() };
                        interp.lookup(name, &fr)?
                    }
                    _ => match env.get(name) {
                        Some(v) => v,
                        None => {
                            return err(MsErr::undef(format!(
                                "Undefined identifier: {}",
                                name
                            )))
                        }
                    },
                };
                match v {
                    Value::Func(_) | Value::Intrinsic(_) => {
                        let r = interp.call_value(&v, vec![])?;
                        stack.push(r);
                    }
                    other => stack.push(other),
                }
            }
            Instr::StoreVar(i) => {
                let v = stack.pop().unwrap_or(Value::Null);
                let name = name_of(*i);
                match name {
                    "globals" => {
                        return err(MsErr::new(
                            "E_ASSIGN",
                            "cannot assign to reserved name 'globals'",
                        ))
                    }
                    "locals" | "outer" | "self" => {
                        return err(MsErr::new(
                            "E_ASSIGN",
                            format!("cannot assign to reserved name '{}'", name),
                        ))
                    }
                    _ => {}
                }
                name_anonymous_func(&v, name);
                env.set_local(name, v);
            }
            Instr::AutoCall0 => {
                let v = stack.pop().unwrap_or(Value::Null);
                match v {
                    Value::Func(_) | Value::Intrinsic(_) => {
                        let r = interp.call_value(&v, vec![])?;
                        stack.push(r);
                    }
                    other => stack.push(other),
                }
            }
            Instr::LoadMember(i) => {
                let o = stack.pop().unwrap_or(Value::Null);
                let v = interp.member_read(&o, &name_of(*i))?;
                stack.push(v);
            }
            Instr::LoadMemberAuto(i) => {
                let o = stack.pop().unwrap_or(Value::Null);
                let v = interp.member_auto(&o, &name_of(*i))?;
                stack.push(v);
            }
            Instr::LoadMemberSelf(i) => {
                let o = stack.pop().unwrap_or(Value::Null);
                let fv = interp.member_read(&o, &name_of(*i))?;
                stack.push(o);
                stack.push(fv);
            }
            Instr::StoreMember(i) => {
                let o = stack.pop().unwrap_or(Value::Null);
                let v = stack.pop().unwrap_or(Value::Null);
                interp.set_member(&o, &name_of(*i), v)?;
            }
            Instr::LoadIndex => {
                let i = stack.pop().unwrap_or(Value::Null);
                let o = stack.pop().unwrap_or(Value::Null);
                let v = interp.get_index(&o, &i)?;
                stack.push(v);
            }
            Instr::LoadIndexSelf => {
                let i = stack.pop().unwrap_or(Value::Null);
                let o = stack.pop().unwrap_or(Value::Null);
                let fv = interp.get_index(&o, &i)?;
                stack.push(o);
                stack.push(fv);
            }
            Instr::StoreIndex => {
                let i = stack.pop().unwrap_or(Value::Null);
                let o = stack.pop().unwrap_or(Value::Null);
                let v = stack.pop().unwrap_or(Value::Null);
                interp.set_index(&o, &i, v)?;
            }
            Instr::BinOp(op) => {
                let b = stack.pop().unwrap_or(Value::Null);
                let a = stack.pop().unwrap_or(Value::Null);
                let v = if *op <= crate::bc::BINOP_POW {
                    interp.binop(binop_str(*op), &a, &b, 0)?
                } else {
                    interp.compare_op(binop_str(*op), &a, &b)?
                };
                stack.push(v);
            }
            Instr::AndJump(t) => {
                let a = match stack.last() {
                    Some(a) => a.clone(),
                    None => Value::Null,
                };
                if a.prob() == 0.0 {
                    stack.pop();
                    stack.push(Value::Num(0.0));
                    ip = *t as usize;
                    continue;
                }
            }
            Instr::OrJump(t) => {
                let a = match stack.last() {
                    Some(a) => a.clone(),
                    None => Value::Null,
                };
                if a.truly() {
                    stack.pop();
                    stack.push(Value::Num(1.0));
                    ip = *t as usize;
                    continue;
                }
            }
            Instr::AndFold => {
                let b = stack.pop().unwrap_or(Value::Null);
                let a = stack.pop().unwrap_or(Value::Null);
                stack.push(ms_and(&a, b));
            }
            Instr::OrFold => {
                let b = stack.pop().unwrap_or(Value::Null);
                let a = stack.pop().unwrap_or(Value::Null);
                stack.push(ms_or(&a, b));
            }
            Instr::Neg => {
                let v = stack.pop().unwrap_or(Value::Null);
                match v {
                    Value::Num(n) => stack.push(Value::Num(-n)),
                    Value::Null => stack.push(Value::Num(0.0)),
                    v => {
                        return err(MsErr::ty(format!(
                            "Type Error: expected a number in unary minus, got {}",
                            crate::format::type_name(&v)
                        )))
                    }
                }
            }
            Instr::Not => {
                let v = stack.pop().unwrap_or(Value::Null);
                stack.push(ms_not(&v));
            }
            Instr::Dup => {
                let v = match stack.last() {
                    Some(v) => v.clone(),
                    None => return err(MsErr::new("E_INTERNAL", "stack underflow")),
                };
                stack.push(v);
            }
            Instr::Rot3 => {
                let n = stack.len();
                if n < 3 {
                    return err(MsErr::new("E_INTERNAL", "stack underflow"));
                }
                let x = stack[n - 3].clone();
                stack[n - 3] = stack[n - 2].clone();
                stack[n - 2] = stack[n - 1].clone();
                stack[n - 1] = x;
            }
            Instr::Swap => {
                let n = stack.len();
                if n < 2 {
                    return err(MsErr::new("E_INTERNAL", "stack underflow"));
                }
                stack.swap(n - 1, n - 2);
            }
            Instr::ChainStep => {
                let acc = stack.pop().unwrap_or(Value::Null);
                let c = stack.pop().unwrap_or(Value::Null);
                let a = match acc {
                    Value::Num(x) => x,
                    _ => 0.0,
                };
                let b = match c {
                    Value::Num(x) => x,
                    _ => 0.0,
                };
                stack.push(Value::Num(a * b));
            }
            Instr::Call(n) => {
                let n = *n as usize;
                if stack.len() < n + 2 {
                    return err(MsErr::new("E_INTERNAL", "call stack underflow"));
                }
                let argv = stack.split_off(stack.len() - n);
                let fv = stack.pop().unwrap_or(Value::Null);
                let selfv = stack.pop().unwrap_or(Value::Null);
                let r = match &fv {
                    Value::Func(_) => interp.call_value_inner(&fv, argv, selfv),
                    Value::Intrinsic(i) => {
                        if i.selfstyle && !matches!(selfv, Value::Null) {
                            (i.f)(interp, selfv, argv)
                        } else {
                            (i.f)(interp, Value::Null, argv)
                        }
                    }
                    _ => interp.call_value(&fv, argv),
                };
                stack.push(r?);
            }
            Instr::CallPop(n) => {
                let n = *n as usize;
                if stack.len() < n + 2 {
                    return err(MsErr::new("E_INTERNAL", "call stack underflow"));
                }
                let argv = stack.split_off(stack.len() - n);
                let fv = stack.pop().unwrap_or(Value::Null);
                let selfv = stack.pop().unwrap_or(Value::Null);
                match &fv {
                    Value::Func(_) => {
                        interp.call_value_inner(&fv, argv, selfv)?;
                    }
                    Value::Intrinsic(i) => {
                        if i.selfstyle && !matches!(selfv, Value::Null) {
                            (i.f)(interp, selfv, argv)?;
                        } else {
                            (i.f)(interp, Value::Null, argv)?;
                        }
                    }
                    _ => {
                        interp.call_value(&fv, argv)?;
                    }
                }
            }
            Instr::MakeClosure(i) => {
                let c = Closure {
                    name: RefCell::new(String::new()),
                    params: vec![],
                    body: vec![],
                    env: env.clone(),
                    outer_fn: Some(env.clone()),
                    bc: Some((prog.clone(), *i as usize)),
                };
                stack.push(Value::Func(Rc::new(c)));
            }
            Instr::Ret => {
                let v = stack.pop().unwrap_or(Value::Null);
                return Err(Signal::Return(v));
            }
            Instr::NewList(n) => {
                let n = *n as usize;
                if stack.len() < n {
                    return err(MsErr::new("E_INTERNAL", "list literal stack underflow"));
                }
                let vals = stack.split_off(stack.len() - n);
                stack.push(Value::list(vals));
            }
            Instr::NewMap(n) => {
                let n = *n as usize;
                if stack.len() < 2 * n {
                    return err(MsErr::new("E_INTERNAL", "map literal stack underflow"));
                }
                // split_off preserves stack order: k1 v1 k2 v2 ...
                let vals = stack.split_off(stack.len() - 2 * n);
                let mut m = IndexMap::new();
                let mut it = vals.into_iter();
                while let (Some(k), Some(v)) = (it.next(), it.next()) {
                    m.insert(k, v);
                }
                stack.push(Value::map(m));
            }
            Instr::Slice => {
                let t = stack.pop().unwrap_or(Value::Null);
                let fr = stack.pop().unwrap_or(Value::Null);
                let o = stack.pop().unwrap_or(Value::Null);
                let v = interp.slice(&o, &fr, &t)?;
                stack.push(v);
            }
            Instr::New => {
                let p = stack.pop().unwrap_or(Value::Null);
                match p {
                    Value::Map(_) => {
                        let mut m = IndexMap::new();
                        m.insert(Value::str("__isa"), p);
                        stack.push(Value::map(m));
                    }
                    v => {
                        return err(MsErr::ty(format!(
                            "new: parent must be a map, got {}",
                            crate::format::type_name(&v)
                        )))
                    }
                }
            }
            Instr::IterPrep(names) => {
                let it = stack.pop().unwrap_or(Value::Null);
                let vars: Vec<String> = names.iter().map(|&i| name_of(i).to_string()).collect();
                let n = vars.len();
                let items = if n == 1 {
                    interp
                        .iter_items(&it)?
                        .into_iter()
                        .map(|v| vec![v])
                        .collect::<Vec<Vec<Value>>>()
                } else {
                    interp.iter_items_multi(&it, n)?
                };
                iters.push(IterState { items, pos: 0, vars });
            }
            Instr::IterNext(t) => {
                let exhausted = {
                    let st = match iters.last_mut() {
                        Some(st) => st,
                        None => return err(MsErr::new("E_INTERNAL", "iterator state underflow")),
                    };
                    if st.pos < st.items.len() {
                        let vals = st.items[st.pos].clone();
                        st.pos += 1;
                        for (name, v) in st.vars.iter().zip(vals.into_iter()) {
                            env.set_local(name, v);
                        }
                        false
                    } else {
                        true
                    }
                };
                if exhausted {
                    ip = *t as usize;
                    continue;
                }
            }
            Instr::IterEnd => {
                iters.pop();
            }
            Instr::Jump(t) => {
                ip = *t as usize;
                continue;
            }
            Instr::JumpIfFalse(t) => {
                let c = stack.pop().unwrap_or(Value::Null);
                if !c.truth() {
                    ip = *t as usize;
                    continue;
                }
            }
            Instr::Line(l) => {
                if *l > 0 {
                    interp.cur_line = Some(*l);
                }
            }
            Instr::ImportSpec(m, a) => {
                let modname = name_of(*m).to_string();
                let alias = name_of(*a).to_string();
                let v = match interp.native_modules.get(&modname) {
                    Some(v) => v.clone(),
                    None => {
                        return err(MsErr::new(
                            "E_IMPORT",
                            format!("import: unknown module '{}'", modname),
                        ))
                    }
                };
                if let Value::Foreign(o) = &v {
                    let init = o.get_member(interp, "__ms_init__");
                    match init {
                        Ok(f) if matches!(f, Value::Intrinsic(_) | Value::Func(_)) => {
                            interp.call_value(&f, vec![])?;
                        }
                        _ => {}
                    }
                }
                env.set_local(&alias, v);
            }
            Instr::BreakRaw => return Err(Signal::Break),
            Instr::ContinueRaw => return Err(Signal::Continue),
            Instr::Unpack(n) => {
                let item = stack.pop().unwrap_or(Value::Null);
                let vals = interp.unpack_item(&item, *n as usize)?;
                stack.extend(vals);
            }
        }
        ip += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interp::Interp;
    use std::cell::RefCell;

    fn run(src: &str) -> Result<String, MsErr> {
        let buf = SharedBuf::default();
        let interp = Interp::new();
        interp.borrow_mut().set_output(Box::new(buf.clone()));
        let r = run_vm(&mut interp.borrow_mut(), src);
        r.map(|_| buf.take())
    }

    #[derive(Default, Clone)]
    struct SharedBuf(Rc<RefCell<Vec<u8>>>);

    impl SharedBuf {
        fn take(&self) -> String {
            String::from_utf8_lossy(&self.0.borrow()).to_string()
        }
    }

    impl std::io::Write for SharedBuf {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn vm_matches_tree_walker() {
        let src = "sum = 0\nfor i in range(1, 10)\n  sum = sum + i\nend\nprint(sum)\n";
        let out = run(src).unwrap();
        assert_eq!(out.trim(), "55");
    }

    #[test]
    fn vm_closures_and_defaults() {
        let src = "f = function(a, b = 10)\n  return a * b\nend\nprint(f(3))\nprint(f(3, 2))\n";
        let out = run(src).unwrap();
        assert_eq!(out, "30\n6\n");
    }

    #[test]
    fn vm_short_circuit_and_chains() {
        let out = run("print(1 < 2 < 3)\nprint(1 < 2 > 5)\nprint(null and \"x\")\nprint(0 or \"y\")\n").unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "1");
        assert_eq!(lines[1], "0");
        assert_eq!(lines[2], "0");
        assert_eq!(lines[3], "1");
    }

    #[test]
    fn vm_break_continue_flow() {
        let src = "s = 0\nfor i in range(1, 10)\n  if i % 2 == 0 then continue\n  if i > 7 then break\n  s = s + i\nend\nprint(s)\n";
        let out = run(src).unwrap();
        assert_eq!(out.trim(), "16");
    }

    #[test]
    fn vm_reserved_assignment_error() {
        let e = run("outer = 5\n").unwrap_err();
        assert_eq!(e.code, "E_ASSIGN");
    }

    #[test]
    fn vm_map_member_and_new() {
        let src = "P = {}\nP.greet = function()\n  return \"hi \" + self.name\nend\no = new P\no.name = \"bob\"\nprint(o.greet())\nprint(\"abc\".upper)\n";
        let out = run(src).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "hi bob");
        assert_eq!(lines[1], "ABC");
    }

    #[test]
    fn vm_error_line_numbers() {
        let e = run("a = 1\nb = a + null\nprint(b.foo)\n").unwrap_err();
        assert_eq!(e.line, Some(3));
        assert_eq!(e.code, "E_KEY");
    }
}
