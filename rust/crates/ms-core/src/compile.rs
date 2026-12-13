//! AST -> bytecode compiler. Emits the instruction set in [`crate::bc`],
//! replicating the tree-walker's evaluation order so the VM is a drop-in
//! replacement for `Interp::run`.
//!
//! Statement lines become `Line` instructions for error reporting; loop
//! variables are named via interned string constants; default parameter
//! expressions compile to 0-arg "thunk" protos evaluated in the callee's
//! fresh environment.

use crate::bc::{binop_code, BcFunc, BcProgram, Instr};
use crate::parser::{Expr, Stmt};
use crate::value::Value;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct CompileErr {
    pub code: String,
    pub msg: String,
    pub line: u32,
}

impl CompileErr {
    fn new(code: &str, msg: impl Into<String>, line: u32) -> CompileErr {
        CompileErr { code: code.to_string(), msg: msg.into(), line }
    }
}

struct LoopCtx {
    /// Instruction index of the continue target (While cond / For IterNext).
    continue_at: usize,
    /// Jump instructions to patch with the loop exit point.
    break_fixups: Vec<usize>,
}

struct FuncCtx {
    code: Vec<Instr>,
    consts: Vec<Value>,
    pool: HashMap<String, u32>,
    loops: Vec<LoopCtx>,
}

impl FuncCtx {
    fn new() -> FuncCtx {
        FuncCtx { code: Vec::new(), consts: Vec::new(), pool: HashMap::new(), loops: Vec::new() }
    }
    fn emit(&mut self, i: Instr) -> usize {
        self.code.push(i);
        self.code.len() - 1
    }
    fn here(&self) -> u32 {
        self.code.len() as u32
    }
    fn patch(&mut self, at: usize, target: u32) {
        match &mut self.code[at] {
            Instr::Jump(t)
            | Instr::JumpIfFalse(t)
            | Instr::AndJump(t)
            | Instr::OrJump(t)
            | Instr::IterNext(t) => *t = target,
            _ => panic!("patch of non-jump instruction"),
        }
    }
    fn name_const(&mut self, name: &str) -> u32 {
        let key = format!("n:{}", name);
        if let Some(&i) = self.pool.get(&key) {
            return i;
        }
        let i = self.consts.len() as u32;
        self.consts.push(Value::str(name));
        self.pool.insert(key, i);
        i
    }
    fn val_const(&mut self, v: Value) -> u32 {
        let key = match &v {
            Value::Num(n) => format!("d:{}", n.to_bits()),
            Value::Str(s) => format!("s:{}", s),
            _ => {
                let i = self.consts.len() as u32;
                self.consts.push(v);
                return i;
            }
        };
        if let Some(&i) = self.pool.get(&key) {
            return i;
        }
        let i = self.consts.len() as u32;
        self.consts.push(v);
        self.pool.insert(key, i);
        i
    }
}

pub fn compile(program: &[Stmt]) -> Result<BcProgram, CompileErr> {
    let mut c = Compiler { funcs: Vec::new() };
    c.compile_func("", &[], program)?;
    Ok(BcProgram { funcs: c.funcs })
}

struct Compiler {
    funcs: Vec<BcFunc>,
}

impl Compiler {
    /// Compile a function proto; returns its program-level index.
    /// Default-parameter expressions become 0-arg thunk protos.
    /// The proto's slot is reserved before its body compiles so nested
    /// FuncLits/thunks get higher indices and the main body stays proto 0.
    fn compile_func(
        &mut self,
        name: &str,
        params: &[(String, Option<Expr>)],
        body: &[Stmt],
    ) -> Result<u32, CompileErr> {
        let idx = self.funcs.len() as u32;
        self.funcs.push(BcFunc::default());
        let mut bc_params = Vec::with_capacity(params.len());
        for (pname, dflt) in params {
            let thunk = match dflt {
                Some(e) => Some(self.compile_thunk(e)?),
                None => None,
            };
            bc_params.push((pname.clone(), thunk));
        }
        let mut ctx = FuncCtx::new();
        self.compile_block(body, &mut ctx)?;
        ctx.emit(Instr::Null);
        ctx.emit(Instr::Ret);
        let code = optimize(ctx.code);
        self.funcs[idx as usize] = BcFunc { name: name.to_string(), params: bc_params, consts: ctx.consts, code };
        Ok(idx)
    }

    fn compile_thunk(&mut self, e: &Expr) -> Result<u32, CompileErr> {
        let mut ctx = FuncCtx::new();
        self.compile_expr(e, &mut ctx)?;
        ctx.emit(Instr::Ret);
        let idx = self.funcs.len() as u32;
        self.funcs.push(BcFunc {
            name: String::new(),
            params: vec![],
            consts: ctx.consts,
            code: ctx.code,
        });
        Ok(idx)
    }

    fn compile_block(&mut self, stmts: &[Stmt], ctx: &mut FuncCtx) -> Result<(), CompileErr> {
        for s in stmts {
            self.compile_stmt(s, ctx)?;
        }
        Ok(())
    }

    fn compile_stmt(&mut self, s: &Stmt, ctx: &mut FuncCtx) -> Result<(), CompileErr> {
        match s {
            Stmt::ExprStmt(e, line) => {
                emit_line(ctx, *line);
                self.compile_expr(e, ctx)?;
                ctx.emit(Instr::Pop);
            }
            Stmt::Assign { target, value, line } => {
                emit_line(ctx, *line);
                self.compile_expr(value, ctx)?;
                self.compile_store(target, ctx)?;
            }
            Stmt::AugAssign { target, op, value, line } => {
                emit_line(ctx, *line);
                match target {
                    Expr::Var { name, .. } => {
                        let c = ctx.name_const(name);
                        ctx.emit(Instr::LoadVar(c));
                    }
                    Expr::Member { obj, name, .. } => {
                        self.compile_expr(obj, ctx)?;
                        let c = ctx.name_const(name);
                        ctx.emit(Instr::LoadMember(c));
                    }
                    Expr::Index { obj, idx, .. } => {
                        self.compile_expr(obj, ctx)?;
                        self.compile_expr(idx, ctx)?;
                        ctx.emit(Instr::LoadIndex);
                    }
                    _ => {
                        return Err(CompileErr::new("E_ASSIGN", "invalid assignment target", *line))
                    }
                }
                self.compile_expr(value, ctx)?;
                let code = binop_code(op)
                    .ok_or_else(|| CompileErr::new("E_TYPE", format!("unknown operator {}", op), *line))?;
                ctx.emit(Instr::BinOp(code));
                self.compile_store(target, ctx)?;
            }
            Stmt::MultiAssign { targets, values, line } => {
                emit_line(ctx, *line);
                if values.len() == 1 {
                    self.compile_expr(&values[0], ctx)?;
                    ctx.emit(Instr::Unpack(targets.len() as u16));
                } else {
                    for v in values {
                        self.compile_expr(v, ctx)?;
                    }
                }
                // Stores run last-to-first: each store pops its value plus the
                // target object/index expressions, keeping the remaining
                // unpacked values on top.
                for t in targets.iter().rev() {
                    self.compile_store(t, ctx)?;
                }
            }
            Stmt::If { branches, else_body, line } => {
                emit_line(ctx, *line);
                let mut end_fixups = Vec::new();
                for (cond, body) in branches {
                    self.compile_expr(cond, ctx)?;
                    let jf = ctx.emit(Instr::JumpIfFalse(0));
                    self.compile_block(body, ctx)?;
                    end_fixups.push(ctx.emit(Instr::Jump(0)));
                    ctx.patch(jf, ctx.here());
                }
                self.compile_block(else_body, ctx)?;
                let end = ctx.here();
                for f in end_fixups {
                    ctx.patch(f, end);
                }
            }
            Stmt::While { cond, body, .. } => {
                let cond_at = ctx.here() as usize;
                self.compile_expr(cond, ctx)?;
                let jf = ctx.emit(Instr::JumpIfFalse(0));
                ctx.loops.push(LoopCtx { continue_at: cond_at, break_fixups: Vec::new() });
                self.compile_block(body, ctx)?;
                let lp = ctx.loops.pop().unwrap();
                ctx.emit(Instr::Jump(cond_at as u32));
                let end = ctx.here();
                for f in lp.break_fixups {
                    ctx.patch(f, end);
                }
                ctx.patch(jf, end);
            }
            Stmt::For { vars, iter, body, .. } => {
                self.compile_expr(iter, ctx)?;
                let names: Vec<u32> = vars.iter().map(|v| ctx.name_const(v)).collect();
                ctx.emit(Instr::IterPrep(names));
                let check_at = ctx.emit(Instr::IterNext(0));
                ctx.loops.push(LoopCtx { continue_at: check_at, break_fixups: Vec::new() });
                self.compile_block(body, ctx)?;
                let lp = ctx.loops.pop().unwrap();
                ctx.emit(Instr::Jump(check_at as u32));
                let cleanup = ctx.here();
                for f in lp.break_fixups {
                    ctx.patch(f, cleanup);
                }
                ctx.emit(Instr::IterEnd);
                ctx.patch(check_at, cleanup);
            }
            Stmt::Return(e, line) => {
                emit_line(ctx, *line);
                match e {
                    Some(e) => self.compile_expr(e, ctx)?,
                    None => {
                        ctx.emit(Instr::Null);
                    }
                }
                ctx.emit(Instr::Ret);
            }
            Stmt::Break(line) => {
                emit_line(ctx, *line);
                if ctx.loops.is_empty() {
                    ctx.emit(Instr::BreakRaw);
                } else {
                    let j = ctx.emit(Instr::Jump(0));
                    ctx.loops.last_mut().unwrap().break_fixups.push(j);
                }
            }
            Stmt::Continue(line) => {
                emit_line(ctx, *line);
                match ctx.loops.last() {
                    Some(lp) => {
                        ctx.emit(Instr::Jump(lp.continue_at as u32));
                    }
                    None => {
                        ctx.emit(Instr::ContinueRaw);
                    }
                }
            }
            Stmt::FuncStmt { name, func, line } => {
                emit_line(ctx, *line);
                self.compile_expr(func, ctx)?;
                let c = ctx.name_const(name);
                ctx.emit(Instr::StoreVar(c));
            }
            Stmt::Import { specs, line } => {
                emit_line(ctx, *line);
                for (modname, alias) in specs {
                    let m = ctx.name_const(modname);
                    let a = ctx.name_const(alias);
                    ctx.emit(Instr::ImportSpec(m, a));
                }
            }
        }
        Ok(())
    }

    /// Compile a store to an assignment target, consuming the value on top
    /// of the stack.
    fn compile_store(&mut self, target: &Expr, ctx: &mut FuncCtx) -> Result<(), CompileErr> {
        match target {
            Expr::Var { name, .. } => {
                let c = ctx.name_const(name);
                ctx.emit(Instr::StoreVar(c));
                Ok(())
            }
            Expr::Member { obj, name, .. } => {
                self.compile_expr(obj, ctx)?;
                let c = ctx.name_const(name);
                ctx.emit(Instr::StoreMember(c));
                Ok(())
            }
            Expr::Index { obj, idx, .. } => {
                self.compile_expr(obj, ctx)?;
                self.compile_expr(idx, ctx)?;
                ctx.emit(Instr::StoreIndex);
                Ok(())
            }
            _ => Err(CompileErr::new(
                "E_ASSIGN",
                "invalid assignment target",
                expr_line(target),
            )),
        }
    }

    /// Compile a value-position expression (auto-invoke rules apply to bare
    /// function reads, matching `Interp::eval`).
    fn compile_expr(&mut self, e: &Expr, ctx: &mut FuncCtx) -> Result<(), CompileErr> {
        match e {
            Expr::Null => {
                ctx.emit(Instr::Null);
            }
            Expr::Num(f) => {
                let c = ctx.val_const(Value::Num(*f));
                ctx.emit(Instr::Const(c));
            }
            Expr::Str(s) => {
                let c = ctx.val_const(Value::str(s.clone()));
                ctx.emit(Instr::Const(c));
            }
            Expr::Bool(b) => {
                let c = ctx.val_const(Value::Num(if *b { 1.0 } else { 0.0 }));
                ctx.emit(Instr::Const(c));
            }
            Expr::Var { name, .. } => {
                let c = ctx.name_const(name);
                ctx.emit(Instr::LoadVar(c));
                ctx.emit(Instr::AutoCall0);
            }
            Expr::FuncRef { operand, .. } => {
                self.compile_ref(operand, ctx)?;
            }
            Expr::ListLit(items) => {
                for it in items {
                    self.compile_expr(it, ctx)?;
                }
                ctx.emit(Instr::NewList(items.len() as u16));
            }
            Expr::MapLit(pairs) => {
                for (k, v) in pairs {
                    self.compile_expr(k, ctx)?;
                    self.compile_expr(v, ctx)?;
                }
                ctx.emit(Instr::NewMap(pairs.len() as u16));
            }
            Expr::FuncLit { params, body, .. } => {
                let idx = self.compile_func("", params, body)?;
                ctx.emit(Instr::MakeClosure(idx));
            }
            Expr::Index { obj, idx, .. } => {
                self.compile_expr(obj, ctx)?;
                self.compile_expr(idx, ctx)?;
                ctx.emit(Instr::LoadIndex);
            }
            Expr::Slice { obj, from, to, .. } => {
                self.compile_expr(obj, ctx)?;
                match from {
                    Some(x) => self.compile_expr(x, ctx)?,
                    None => {
                        ctx.emit(Instr::Null);
                    }
                }
                match to {
                    Some(x) => self.compile_expr(x, ctx)?,
                    None => {
                        ctx.emit(Instr::Null);
                    }
                }
                ctx.emit(Instr::Slice);
            }
            Expr::Member { obj, name, .. } => {
                self.compile_expr(obj, ctx)?;
                let c = ctx.name_const(name);
                ctx.emit(Instr::LoadMemberAuto(c));
            }
            Expr::Call { callee, args, .. } => {
                self.compile_callee(callee, ctx)?;
                for a in args {
                    self.compile_expr(a, ctx)?;
                }
                ctx.emit(Instr::Call(args.len() as u16));
            }
            Expr::BinOp { op, l, r, .. } => {
                if *op == "and" {
                    self.compile_expr(l, ctx)?;
                    let j = ctx.emit(Instr::AndJump(0));
                    self.compile_expr(r, ctx)?;
                    ctx.emit(Instr::AndFold);
                    ctx.patch(j, ctx.here());
                    return Ok(());
                }
                if *op == "or" {
                    self.compile_expr(l, ctx)?;
                    let j = ctx.emit(Instr::OrJump(0));
                    self.compile_expr(r, ctx)?;
                    ctx.emit(Instr::OrFold);
                    ctx.patch(j, ctx.here());
                    return Ok(());
                }
                self.compile_expr(l, ctx)?;
                self.compile_expr(r, ctx)?;
                let code = binop_code(op)
                    .ok_or_else(|| CompileErr::new("E_TYPE", format!("unknown operator {}", op), expr_line(e)))?;
                ctx.emit(Instr::BinOp(code));
            }
            Expr::UnaryNeg(x) => {
                self.compile_expr(x, ctx)?;
                ctx.emit(Instr::Neg);
            }
            Expr::Not(x) => {
                self.compile_expr(x, ctx)?;
                ctx.emit(Instr::Not);
            }
            Expr::CompareChain { first, ops, .. } => {
                // Stack layout through the chain: [acc, prev]; each step
                // computes prev op rexpr and folds it into acc, keeping
                // rexpr's value as the next prev (matches the tree-walker's
                // eager consecutive-operand semantics).
                self.compile_expr(first, ctx)?;
                for (i, (op, rexpr)) in ops.iter().enumerate() {
                    ctx.emit(Instr::Dup);
                    self.compile_expr(rexpr, ctx)?;
                    let code = binop_code(op).ok_or_else(|| {
                        CompileErr::new("E_TYPE", format!("unknown operator {}", op), expr_line(e))
                    })?;
                    ctx.emit(Instr::BinOp(code));
                    if i == 0 {
                        ctx.emit(Instr::Swap);
                    } else {
                        ctx.emit(Instr::Rot3);
                        ctx.emit(Instr::ChainStep);
                        ctx.emit(Instr::Swap);
                    }
                }
                if !ops.is_empty() {
                    ctx.emit(Instr::Pop);
                }
            }
            Expr::IsA { x, tt, .. } => {
                self.compile_expr(x, ctx)?;
                self.compile_expr(tt, ctx)?;
                ctx.emit(Instr::BinOp(crate::bc::BINOP_ISA));
            }
            Expr::New { parent, .. } => {
                self.compile_expr(parent, ctx)?;
                ctx.emit(Instr::New);
            }
        }
        Ok(())
    }

    /// Compile a call callee: pushes [selfv, f] with NO auto-invoke of the
    /// callee itself (matching `Interp::eval_call`'s eval_ref discipline).
    fn compile_callee(&mut self, callee: &Expr, ctx: &mut FuncCtx) -> Result<(), CompileErr> {
        match callee {
            Expr::Var { name, .. } => {
                ctx.emit(Instr::Null);
                let c = ctx.name_const(name);
                ctx.emit(Instr::LoadVar(c));
            }
            Expr::Member { obj, name, .. } => {
                self.compile_expr(obj, ctx)?;
                let c = ctx.name_const(name);
                ctx.emit(Instr::LoadMemberSelf(c));
            }
            Expr::Index { obj, idx, .. } => {
                self.compile_expr(obj, ctx)?;
                self.compile_expr(idx, ctx)?;
                ctx.emit(Instr::LoadIndexSelf);
            }
            Expr::FuncRef { operand, .. } => {
                ctx.emit(Instr::Null);
                self.compile_ref(operand, ctx)?;
            }
            other => {
                ctx.emit(Instr::Null);
                self.compile_expr(other, ctx)?;
            }
        }
        Ok(())
    }

    /// Compile a reference-position read (no auto-invoke; matches
    /// `Interp::eval_ref`, used by `@name` and AugAssign old-value reads).
    fn compile_ref(&mut self, e: &Expr, ctx: &mut FuncCtx) -> Result<(), CompileErr> {
        match e {
            Expr::Var { name, .. } => {
                let c = ctx.name_const(name);
                ctx.emit(Instr::LoadVar(c));
            }
            Expr::Member { obj, name, .. } => {
                self.compile_expr(obj, ctx)?;
                let c = ctx.name_const(name);
                ctx.emit(Instr::LoadMember(c));
            }
            Expr::Index { obj, idx, .. } => {
                self.compile_expr(obj, ctx)?;
                self.compile_expr(idx, ctx)?;
                ctx.emit(Instr::LoadIndex);
            }
            Expr::FuncRef { operand, .. } => {
                self.compile_ref(operand, ctx)?;
            }
            other => {
                self.compile_expr(other, ctx)?;
            }
        }
        Ok(())
    }
}

fn emit_line(ctx: &mut FuncCtx, line: u32) {
    if line > 0 {
        ctx.emit(Instr::Line(line));
    }
}

/// Peephole fusion of the hottest instruction pairs. Fusing shortens the
/// code, so jump targets are remapped through an old->new index table.
fn optimize(code: Vec<Instr>) -> Vec<Instr> {
    let n = code.len();
    let mut map = vec![usize::MAX; n];
    let mut out: Vec<Instr> = Vec::with_capacity(n);
    let mut i = 0usize;
    while i < n {
        let fused = if i + 1 < n {
            match (&code[i], &code[i + 1]) {
                (Instr::LoadVar(a), Instr::AutoCall0) => Some(Instr::LoadVarAuto(*a)),
                (Instr::Call(a), Instr::Pop) => Some(Instr::CallPop(*a)),
                _ => None,
            }
        } else {
            None
        };
        map[i] = out.len();
        match fused {
            Some(f) => {
                out.push(f);
                map[i + 1] = out.len();
                i += 2;
            }
            None => {
                out.push(code[i].clone());
                i += 1;
            }
        }
    }
    for instr in out.iter_mut() {
        match instr {
            Instr::Jump(t) | Instr::JumpIfFalse(t) | Instr::AndJump(t) | Instr::OrJump(t)
            | Instr::IterNext(t) => {
                let nt = map[*t as usize];
                if nt != usize::MAX {
                    *t = nt as u32;
                }
            }
            _ => {}
        }
    }
    out
}

fn expr_line(e: &Expr) -> u32 {
    match e {
        Expr::Var { line, .. }
        | Expr::FuncRef { line, .. }
        | Expr::Index { line, .. }
        | Expr::Slice { line, .. }
        | Expr::Member { line, .. }
        | Expr::Call { line, .. }
        | Expr::BinOp { line, .. }
        | Expr::CompareChain { line, .. }
        | Expr::IsA { line, .. }
        | Expr::New { line, .. }
        | Expr::FuncLit { line, .. } => *line,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bc::BcProgram;

    fn compile_src(src: &str) -> BcProgram {
        let ast = crate::parser::parse(src).expect("parse");
        match compile(&ast) {
            Ok(p) => p,
            Err(e) => panic!("compile failed: {}: {}", e.code, e.msg),
        }
    }

    #[test]
    fn compiles_simple_program() {
        let prog = compile_src("x = 1 + 2\nprint(x)\n");
        assert_eq!(prog.funcs.len(), 1);
        assert!(matches!(prog.funcs[0].code.last(), Some(Instr::Ret)));
        assert!(prog
            .funcs[0]
            .code
            .iter()
            .any(|i| matches!(i, Instr::BinOp(crate::bc::BINOP_ADD))));
    }

    #[test]
    fn loop_jump_targets_are_in_range() {
        let prog = compile_src(
            "for i in range(5)\n  if i > 2 then break\n  print(i)\nend\nwhile true\n  continue\nend\n",
        );
        let code = &prog.funcs[0].code;
        let n = code.len() as u32;
        for i in code {
            let targets: Vec<u32> = match i {
                Instr::Jump(t) | Instr::JumpIfFalse(t) | Instr::AndJump(t) | Instr::OrJump(t) | Instr::IterNext(t) => {
                    vec![*t]
                }
                _ => vec![],
            };
            for t in targets {
                assert!(t <= n, "jump target {} out of range {}", t, n);
            }
        }
    }

    #[test]
    fn nested_functions_and_defaults() {
        let prog = compile_src("f = function(a, b = 2)\n  return a + b\nend\nprint(f(1))\n");
        assert!(prog.funcs.len() >= 2);
        let has_thunk = prog.funcs.iter().any(|f| f.params.iter().any(|p| p.1.is_some()));
        assert!(has_thunk, "default param should produce a thunk");
        assert!(prog
            .funcs
            .iter()
            .any(|f| f.code.iter().any(|i| matches!(i, Instr::MakeClosure(_)))));
    }

    #[test]
    fn invalid_assignment_target_is_compile_error() {
        let ast = crate::parser::parse("1 = 2\n").expect("parse");
        match compile(&ast) {
            Ok(_) => panic!("expected compile error"),
            Err(e) => assert_eq!(e.code, "E_ASSIGN"),
        }
    }

    #[test]
    fn short_circuit_layout() {
        let prog = compile_src("x = 0 and 5\ny = 1 or 9\n");
        let code = &prog.funcs[0].code;
        assert!(code.iter().any(|i| matches!(i, Instr::AndJump(_))));
        assert!(code.iter().any(|i| matches!(i, Instr::OrJump(_))));
        assert!(code.iter().any(|i| matches!(i, Instr::AndFold)));
        assert!(code.iter().any(|i| matches!(i, Instr::OrFold)));
    }
}
