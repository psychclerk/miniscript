//! Bytecode definitions for the MiniScript VM: instructions, function
//! prototypes, programs, and a compact binary serialization (".msb").
//!
//! Stack-machine model; all values are [`Value`]s shared with the
//! tree-walking interpreter so closures, intrinsics, host objects and the
//! gui bridge interoperate unchanged.

use crate::value::Value;
use std::collections::HashMap;

/// One bytecode instruction. Operand widths: u8 flags, u16 counts,
/// u32 const/code indices (fixed-width little-endian on the wire).
#[derive(Debug, Clone, PartialEq)]
pub enum Instr {
    /// Push `consts[i]`.
    Const(u32),
    /// Push Null.
    Null,
    /// Discard top of stack.
    Pop,
    /// Read a variable (env chain walk; `globals`/`locals`/`outer`/`self`
    /// resolve as namespaces). No auto-invoke.
    LoadVar(u32),
    /// LoadVar + AutoCall0 fused (value-position variable read).
    LoadVarAuto(u32),
    /// Assignment semantics: reserved-name check, anonymous-function naming,
    /// set_local.
    StoreVar(u32),
    /// Pop a value; if Func/Intrinsic, call it with 0 args and push the
    /// result, otherwise push it back (bare-read auto-invoke rule).
    AutoCall0,
    /// Pop obj, push member_read(obj, name). No auto-invoke.
    LoadMember(u32),
    /// Pop obj, push member_auto(obj, name) (auto-invokes 0-arg methods).
    LoadMemberAuto(u32),
    /// Pop obj, push obj then member_read(obj, name) — the call-callee
    /// layout: [selfv, f].
    LoadMemberSelf(u32),
    /// Pop v, pop obj, set_member(obj, name, v).
    StoreMember(u32),
    /// Pop idx, pop obj, push get_index(obj, idx).
    LoadIndex,
    /// Pop idx, pop obj, push obj then get_index(obj, idx).
    LoadIndexSelf,
    /// Pop v, pop idx, pop obj, set_index(obj, idx, v).
    StoreIndex,
    /// Pop b, pop a, push op(a, b).
    /// 0..=5: + - * / % ^ (binop); 6..=11: == != < > <= >=; 12: isa.
    BinOp(u8),
    /// Peek a; `and` short-circuit: prob(a)==0 -> pop, push 0, jump.
    AndJump(u32),
    /// Peek a; `or` short-circuit: truly(a) -> pop, push 1, jump.
    OrJump(u32),
    /// Pop b, pop a, push ms_and(a, b).
    AndFold,
    /// Pop b, pop a, push ms_or(a, b).
    OrFold,
    /// Pop v, push -v (numeric; Null -> 0).
    Neg,
    /// Pop v, push ms_not(v).
    Not,
    /// Duplicate the top of the stack.
    Dup,
    /// Rotate top three: [x, y, z] -> [y, z, x].
    Rot3,
    /// Swap top two stack values.
    Swap,
    /// Pop acc, pop c; push Num((acc as num or 0) * (c as num or 0)) —
    /// the i>0 compare-chain fold step.
    ChainStep,
    /// Stack [selfv, f, arg1..argn] -> call f (full eval_call dispatch).
    Call(u16),
    /// Call + Pop fused (statement-position call).
    CallPop(u16),
    /// Create a closure from program func `i` bound to the current env.
    MakeClosure(u32),
    /// Pop value; return it from the current function.
    Ret,
    /// Pop n values, push them as a new list.
    NewList(u16),
    /// Pop 2n values (k1 v1 ... kn vn pushed in source order), push a map.
    NewMap(u16),
    /// Pop to, pop from, pop obj; push slice(obj, from, to).
    Slice,
    /// Pop parent; push `new` map with __isa = parent.
    New,
    /// Pop iterable; build iteration tuples for `n` loop variables whose
    /// names are the given const indices.
    IterPrep(Vec<u32>),
    /// Advance the innermost iterator: assign next tuple to the loop vars,
    /// or jump to `target` when exhausted.
    IterNext(u32),
    /// Pop the innermost iterator state.
    IterEnd,
    /// Unconditional jump.
    Jump(u32),
    /// Pop cond; if not truthy, jump.
    JumpIfFalse(u32),
    /// Set the interpreter's current line (0 = leave unchanged).
    Line(u32),
    /// Import module (const `m`) as alias (const `a`), running __ms_init__.
    ImportSpec(u32, u32),
    /// Propagate Signal::Break (used when outside any loop).
    BreakRaw,
    /// Propagate Signal::Continue (used when outside any loop).
    ContinueRaw,
    /// Pop one value and push its first `n` unpacked components.
    Unpack(u16),
}

pub const BINOP_ADD: u8 = 0;
pub const BINOP_SUB: u8 = 1;
pub const BINOP_MUL: u8 = 2;
pub const BINOP_DIV: u8 = 3;
pub const BINOP_MOD: u8 = 4;
pub const BINOP_POW: u8 = 5;
pub const BINOP_EQ: u8 = 6;
pub const BINOP_NE: u8 = 7;
pub const BINOP_LT: u8 = 8;
pub const BINOP_GT: u8 = 9;
pub const BINOP_LE: u8 = 10;
pub const BINOP_GE: u8 = 11;
pub const BINOP_ISA: u8 = 12;

pub fn binop_code(op: &str) -> Option<u8> {
    Some(match op {
        "+" => BINOP_ADD,
        "-" => BINOP_SUB,
        "*" => BINOP_MUL,
        "/" => BINOP_DIV,
        "%" => BINOP_MOD,
        "^" => BINOP_POW,
        "==" => BINOP_EQ,
        "!=" => BINOP_NE,
        "<" => BINOP_LT,
        ">" => BINOP_GT,
        "<=" => BINOP_LE,
        ">=" => BINOP_GE,
        "isa" => BINOP_ISA,
        _ => return None,
    })
}

pub fn binop_str(code: u8) -> &'static str {
    match code {
        BINOP_ADD => "+",
        BINOP_SUB => "-",
        BINOP_MUL => "*",
        BINOP_DIV => "/",
        BINOP_MOD => "%",
        BINOP_POW => "^",
        BINOP_EQ => "==",
        BINOP_NE => "!=",
        BINOP_LT => "<",
        BINOP_GT => ">",
        BINOP_LE => "<=",
        BINOP_GE => ">=",
        BINOP_ISA => "isa",
        _ => "?",
    }
}

/// A compiled function prototype. Params carry an optional *thunk* — the
/// index of a 0-arg proto whose body evaluates the default expression in
/// the callee's fresh environment.
#[derive(Clone, Default)]
pub struct BcFunc {
    pub name: String,
    pub params: Vec<(String, Option<u32>)>,
    pub consts: Vec<Value>,
    pub code: Vec<Instr>,
}

/// A compiled program: proto 0 is the top-level body.
#[derive(Clone, Default)]
pub struct BcProgram {
    pub funcs: Vec<BcFunc>,
}

impl BcProgram {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.raw(b"MSBC");
        w.u32(1); // version
        w.u32(self.funcs.len() as u32);
        for f in &self.funcs {
            w.str(&f.name);
            w.u32(f.params.len() as u32);
            for (pname, dflt) in &f.params {
                w.str(pname);
                match dflt {
                    Some(t) => {
                        w.u8(1);
                        w.u32(*t);
                    }
                    None => w.u8(0),
                }
            }
            w.u32(f.consts.len() as u32);
            for c in &f.consts {
                match c {
                    Value::Num(n) => {
                        w.u8(0);
                        w.u64(n.to_bits());
                    }
                    Value::Str(s) => {
                        w.u8(1);
                        w.str(s);
                    }
                    _ => {
                        w.u8(2);
                    }
                }
            }
            w.u32(f.code.len() as u32);
            for i in &f.code {
                write_instr(&mut w, i);
            }
        }
        w.buf
    }

    pub fn from_bytes(data: &[u8]) -> Result<BcProgram, String> {
        let mut r = Reader::new(data);
        if r.raw(4)? != b"MSBC" {
            return Err("not a MiniScript bytecode file (bad magic)".to_string());
        }
        let ver = r.u32()?;
        if ver != 1 {
            return Err(format!("unsupported bytecode version {}", ver));
        }
        let nfuncs = r.u32()?;
        let mut funcs = Vec::with_capacity(nfuncs.min(1 << 20) as usize);
        for _ in 0..nfuncs {
            let name = r.str()?;
            let nparams = r.u32()?;
            let mut params = Vec::with_capacity(nparams.min(1 << 16) as usize);
            for _ in 0..nparams {
                let pname = r.str()?;
                let dflt = match r.u8()? {
                    0 => None,
                    _ => Some(r.u32()?),
                };
                params.push((pname, dflt));
            }
            let nconsts = r.u32()?;
            let mut consts = Vec::with_capacity(nconsts.min(1 << 24) as usize);
            for _ in 0..nconsts {
                consts.push(match r.u8()? {
                    0 => Value::Num(f64::from_bits(r.u64()?)),
                    1 => Value::str(r.str()?),
                    _ => Value::Null,
                });
            }
            let ncode = r.u32()?;
            let mut code = Vec::with_capacity(ncode.min(1 << 26) as usize);
            for _ in 0..ncode {
                code.push(read_instr(&mut r)?);
            }
            funcs.push(BcFunc { name, params, consts, code });
        }
        Ok(BcProgram { funcs })
    }
}

// ---- binary helpers ----

struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn new() -> Writer {
        Writer { buf: Vec::new() }
    }
    fn raw(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.raw(s.as_bytes());
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.pos + n > self.data.len() {
            return Err("truncated bytecode file".to_string());
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn raw(&mut self, n: usize) -> Result<&'a [u8], String> {
        self.take(n)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn str(&mut self) -> Result<String, String> {
        let len = self.u32()? as usize;
        if len > 1 << 28 {
            return Err("unreasonable string length in bytecode".to_string());
        }
        String::from_utf8(self.take(len)?.to_vec())
            .map_err(|_| "invalid utf8 in bytecode".to_string())
    }
}

fn write_instr(w: &mut Writer, i: &Instr) {
    match i {
        Instr::Const(a) => tag_u32(w, 0, *a),
        Instr::Null => tag(w, 1),
        Instr::Pop => tag(w, 2),
        Instr::LoadVar(a) => tag_u32(w, 3, *a),
        Instr::StoreVar(a) => tag_u32(w, 4, *a),
        Instr::AutoCall0 => tag(w, 5),
        Instr::LoadMember(a) => tag_u32(w, 6, *a),
        Instr::LoadMemberAuto(a) => tag_u32(w, 7, *a),
        Instr::LoadMemberSelf(a) => tag_u32(w, 8, *a),
        Instr::StoreMember(a) => tag_u32(w, 9, *a),
        Instr::LoadIndex => tag(w, 10),
        Instr::LoadIndexSelf => tag(w, 11),
        Instr::StoreIndex => tag(w, 12),
        Instr::BinOp(a) => tag_u8(w, 13, *a),
        Instr::AndJump(a) => tag_u32(w, 14, *a),
        Instr::OrJump(a) => tag_u32(w, 15, *a),
        Instr::AndFold => tag(w, 16),
        Instr::OrFold => tag(w, 17),
        Instr::Neg => tag(w, 18),
        Instr::Not => tag(w, 19),
        Instr::Dup => tag(w, 20),
        Instr::Rot3 => tag(w, 21),
        Instr::Swap => tag(w, 22),
        Instr::ChainStep => tag(w, 23),
        Instr::Call(a) => tag_u16(w, 24, *a),
        Instr::MakeClosure(a) => tag_u32(w, 25, *a),
        Instr::Ret => tag(w, 26),
        Instr::NewList(a) => tag_u16(w, 27, *a),
        Instr::NewMap(a) => tag_u16(w, 28, *a),
        Instr::Slice => tag(w, 29),
        Instr::New => tag(w, 30),
        Instr::IterPrep(names) => {
            tag(w, 31);
            w.u32(names.len() as u32);
            for &n in names {
                w.u32(n);
            }
        }
        Instr::IterNext(a) => tag_u32(w, 32, *a),
        Instr::IterEnd => tag(w, 33),
        Instr::Jump(a) => tag_u32(w, 34, *a),
        Instr::JumpIfFalse(a) => tag_u32(w, 35, *a),
        Instr::Line(a) => tag_u32(w, 36, *a),
        Instr::ImportSpec(a, b) => {
            tag(w, 37);
            w.u32(*a);
            w.u32(*b);
        }
        Instr::BreakRaw => tag(w, 38),
        Instr::ContinueRaw => tag(w, 39),
        Instr::Unpack(a) => tag_u16(w, 40, *a),
        Instr::LoadVarAuto(a) => tag_u32(w, 41, *a),
        Instr::CallPop(a) => tag_u16(w, 42, *a),
    }
}

fn read_instr(r: &mut Reader) -> Result<Instr, String> {
    Ok(match r.u8()? {
        0 => Instr::Const(r.u32()?),
        1 => Instr::Null,
        2 => Instr::Pop,
        3 => Instr::LoadVar(r.u32()?),
        41 => Instr::LoadVarAuto(r.u32()?),
        42 => Instr::CallPop(r.u16()?),
        4 => Instr::StoreVar(r.u32()?),
        5 => Instr::AutoCall0,
        6 => Instr::LoadMember(r.u32()?),
        7 => Instr::LoadMemberAuto(r.u32()?),
        8 => Instr::LoadMemberSelf(r.u32()?),
        9 => Instr::StoreMember(r.u32()?),
        10 => Instr::LoadIndex,
        11 => Instr::LoadIndexSelf,
        12 => Instr::StoreIndex,
        13 => Instr::BinOp(r.u8()?),
        14 => Instr::AndJump(r.u32()?),
        15 => Instr::OrJump(r.u32()?),
        16 => Instr::AndFold,
        17 => Instr::OrFold,
        18 => Instr::Neg,
        19 => Instr::Not,
        20 => Instr::Dup,
        21 => Instr::Rot3,
        22 => Instr::Swap,
        23 => Instr::ChainStep,
        24 => Instr::Call(r.u16()?),
        25 => Instr::MakeClosure(r.u32()?),
        26 => Instr::Ret,
        27 => Instr::NewList(r.u16()?),
        28 => Instr::NewMap(r.u16()?),
        29 => Instr::Slice,
        30 => Instr::New,
        31 => {
            let n = r.u32()? as usize;
            if n > 1 << 12 {
                return Err("unreasonable IterPrep operand".to_string());
            }
            let mut names = Vec::with_capacity(n);
            for _ in 0..n {
                names.push(r.u32()?);
            }
            Instr::IterPrep(names)
        }
        32 => Instr::IterNext(r.u32()?),
        33 => Instr::IterEnd,
        34 => Instr::Jump(r.u32()?),
        35 => Instr::JumpIfFalse(r.u32()?),
        36 => Instr::Line(r.u32()?),
        37 => Instr::ImportSpec(r.u32()?, r.u32()?),
        38 => Instr::BreakRaw,
        39 => Instr::ContinueRaw,
        40 => Instr::Unpack(r.u16()?),
        other => return Err(format!("unknown instruction tag {}", other)),
    })
}

fn tag(w: &mut Writer, t: u8) {
    w.u8(t);
}

fn tag_u8(w: &mut Writer, t: u8, a: u8) {
    w.u8(t);
    w.u8(a);
}

fn tag_u16(w: &mut Writer, t: u8, a: u16) {
    w.u8(t);
    w.u16(a);
}

fn tag_u32(w: &mut Writer, t: u8, a: u32) {
    w.u8(t);
    w.u32(a);
}

/// Interning pool shared by the compiler (kept here so both bc.rs and
/// compile.rs can reference the same key scheme).
pub type ConstPool = HashMap<String, u32>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut f0 = BcFunc {
            name: "main".into(),
            params: vec![],
            consts: vec![Value::Num(1.5), Value::str("hi")],
            code: vec![
                Instr::Const(0),
                Instr::Line(7),
                Instr::ImportSpec(1, 1),
                Instr::IterPrep(vec![1, 0]),
                Instr::BinOp(BINOP_ISA),
                Instr::ChainStep,
                Instr::Unpack(2),
                Instr::Ret,
            ],
        };
        f0.params.push(("x".into(), None));
        let prog = BcProgram { funcs: vec![f0] };
        let bytes = prog.to_bytes();
        let back = BcProgram::from_bytes(&bytes).unwrap();
        assert_eq!(back.funcs.len(), 1);
        assert_eq!(back.funcs[0].name, "main");
        assert_eq!(back.funcs[0].params.len(), 1);
        assert_eq!(back.funcs[0].params[0].0, "x");
        assert!(back.funcs[0].params[0].1.is_none());
        assert_eq!(back.funcs[0].code, prog.funcs[0].code);
        assert_eq!(back.funcs[0].consts.len(), 2);
        match &back.funcs[0].consts[1] {
            Value::Str(s) => assert_eq!(s.as_str(), "hi"),
            _ => panic!("const type"),
        }
    }

    #[test]
    fn rejects_bad_magic() {
        assert!(BcProgram::from_bytes(b"XXXX junk").is_err());
    }

    #[test]
    fn thunk_params_round_trip() {
        let mut f = BcFunc::default();
        f.params.push(("n".into(), Some(3)));
        let prog = BcProgram { funcs: vec![f] };
        let back = BcProgram::from_bytes(&prog.to_bytes()).unwrap();
        assert_eq!(back.funcs[0].params[0].1, Some(3));
    }

    #[test]
    fn pool_type_alias_usable() {
        let mut p: ConstPool = HashMap::new();
        p.insert("n:x".to_string(), 0);
        assert_eq!(p.get("n:x"), Some(&0));
    }
}
