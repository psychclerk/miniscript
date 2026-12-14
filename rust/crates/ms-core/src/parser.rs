//! AST + recursive-descent parser (Pratt expressions) for the dialect.
//! Precedence: or < and < not < compare-chain (+ isa) < +- < */% < unary- < ^ < postfix.

use crate::lexer::{lex, Tok, Token};

#[derive(Debug, Clone)]
pub enum Expr {
    Null,
    Num(f64),
    Str(String),
    Bool(bool),
    Var { name: String, line: u32 },
    FuncRef { operand: Box<Expr>, line: u32 },
    ListLit(Vec<Expr>),
    MapLit(Vec<(Expr, Expr)>),
    FuncLit {
        params: Vec<(String, Option<Expr>)>,
        body: Vec<Stmt>,
        line: u32,
    },
    Index { obj: Box<Expr>, idx: Box<Expr>, line: u32 },
    Slice { obj: Box<Expr>, from: Option<Box<Expr>>, to: Option<Box<Expr>>, line: u32 },
    Member { obj: Box<Expr>, name: String, line: u32 },
    Call { callee: Box<Expr>, args: Vec<Expr>, line: u32 },
    BinOp { op: &'static str, l: Box<Expr>, r: Box<Expr>, line: u32 },
    UnaryNeg(Box<Expr>),
    Not(Box<Expr>),
    CompareChain { first: Box<Expr>, ops: Vec<(&'static str, Expr)>, line: u32 },
    IsA { x: Box<Expr>, tt: Box<Expr>, line: u32 },
    New { parent: Box<Expr>, line: u32 },
}

#[derive(Debug, Clone)]
pub enum Stmt {
    ExprStmt(Expr, u32),
    Assign { target: Expr, value: Expr, line: u32 },
    AugAssign { target: Expr, op: &'static str, value: Expr, line: u32 },
    MultiAssign { targets: Vec<Expr>, values: Vec<Expr>, line: u32 },
    If { branches: Vec<(Expr, Vec<Stmt>)>, else_body: Vec<Stmt>, line: u32 },
    While { cond: Expr, body: Vec<Stmt>, line: u32 },
    For { vars: Vec<String>, iter: Expr, body: Vec<Stmt>, line: u32 },
    Return(Option<Expr>, u32),
    Break(u32),
    Continue(u32),
    FuncStmt { name: String, func: Expr, line: u32 },
    Import { specs: Vec<(String, String)>, line: u32 },
}

#[derive(Debug)]
pub struct ParseErr {
    pub msg: String,
    pub line: u32,
}

pub fn parse(src: &str) -> Result<Vec<Stmt>, ParseErr> {
    let toks = lex(src).map_err(|e| ParseErr { msg: e.msg, line: e.line })?;
    let mut p = Parser { toks, pos: 0, stmt_start: false };
    p.parse_program()
}

struct Parser {
    toks: Vec<Token>,
    pos: usize,
    stmt_start: bool,
}

type PResult<T> = Result<T, ParseErr>;

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }
    fn line(&self) -> u32 {
        self.toks[self.pos].line
    }
    fn advance(&mut self) -> Tok {
        let t = self.toks[self.pos].tok.clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn is_op(&self, o: &str) -> bool {
        matches!(self.peek(), Tok::Op { op: x, .. } if *x == o)
    }
    fn is_kw(&self, k: &str) -> bool {
        matches!(self.peek(), Tok::Kw(x) if *x == k)
    }
    fn eat_op(&mut self, o: &str) -> bool {
        if self.is_op(o) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn eat_kw(&mut self, k: &str) -> bool {
        if self.is_kw(k) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn expect_op(&mut self, o: &str) -> PResult<()> {
        if !self.eat_op(o) {
            return Err(self.fail(format!("expected '{}'", o)));
        }
        Ok(())
    }
    fn fail(&self, msg: impl Into<String>) -> ParseErr {
        ParseErr { msg: msg.into(), line: self.line() }
    }

    fn parse_program(&mut self) -> PResult<Vec<Stmt>> {
        self.skip_eols();
        let mut out = Vec::new();
        while !matches!(self.peek(), Tok::Eof) {
            out.push(self.parse_statement()?);
            self.skip_eols();
        }
        Ok(out)
    }

    fn skip_eols(&mut self) {
        while matches!(self.peek(), Tok::Eol) {
            self.advance();
        }
    }

    fn parse_block(&mut self, stops: &[&str]) -> PResult<Vec<Stmt>> {
        self.skip_eols();
        let mut out = Vec::new();
        loop {
            if matches!(self.peek(), Tok::Eof) {
                return Err(self.fail("unexpected end of input while parsing block"));
            }
            if let Tok::Kw(k) = self.peek() {
                if stops.contains(k) {
                    break;
                }
            }
            out.push(self.parse_statement()?);
            self.skip_eols();
        }
        Ok(out)
    }

    fn parse_statement(&mut self) -> PResult<Stmt> {
        let line = self.line();
        if self.is_kw("if") {
            return self.parse_if();
        }
        if self.is_kw("while") {
            self.advance();
            let cond = self.parse_expr()?;
            let body = self.parse_block(&["end"])?;
            self.expect_kw_end("while")?;
            return Ok(Stmt::While { cond, body, line });
        }
        if self.is_kw("for") {
            return self.parse_for();
        }
        if self.is_kw("return") {
            self.advance();
            if matches!(self.peek(), Tok::Eol | Tok::Eof)
                || self.is_kw("end")
                || self.is_kw("else")
            {
                return Ok(Stmt::Return(None, line));
            }
            let e = self.parse_expr()?;
            return Ok(Stmt::Return(Some(e), line));
        }
        if self.is_kw("break") {
            self.advance();
            return Ok(Stmt::Break(line));
        }
        if self.is_kw("continue") {
            self.advance();
            return Ok(Stmt::Continue(line));
        }
        if self.is_kw("import") {
            self.advance();
            let mut specs = Vec::new();
            loop {
                let name = match self.advance() {
                    Tok::Ident(s) => s,
                    Tok::Str(s) => s,
                    _ => return Err(self.fail("expected module name after 'import'")),
                };
                let mut alias = name.split('.').last().unwrap().to_string();
                if self.eat_kw("as") {
                    match self.advance() {
                        Tok::Ident(s) => alias = s,
                        _ => return Err(self.fail("expected alias after 'as'")),
                    }
                }
                specs.push((name, alias));
                if self.eat_op(",") {
                    self.skip_eols();
                    continue;
                }
                break;
            }
            return Ok(Stmt::Import { specs, line });
        }
        // function-statement form: function NAME(params) ... end function
        if self.is_kw("function") {
            let save = self.pos;
            self.advance();
            if let Tok::Ident(name) = self.peek().clone() {
                self.advance();
                let func = self.parse_func_lit(line)?;
                return Ok(Stmt::FuncStmt { name, func, line });
            }
            self.pos = save; // fall through: it was an expression
        }
        // assignment / aug-assign / multi-assign / expression
        self.stmt_start = true;
        let first = self.parse_expr()?;
        self.stmt_start = false;
        for aug in ["+=", "-=", "*=", "/=", "%=", "^="] {
            if self.is_op(aug) {
                self.advance();
                let rhs = self.parse_expr()?;
                let op = match aug {
                    "+=" => "+",
                    "-=" => "-",
                    "*=" => "*",
                    "/=" => "/",
                    "^=" => "^",
                    _ => "%",
                };
                return Ok(Stmt::AugAssign { target: first, op, value: rhs, line });
            }
        }
        if self.is_op("=") {
            self.advance();
            let rhs = self.parse_expr()?;
            return Ok(Stmt::Assign { target: first, value: rhs, line });
        }
        if self.is_op(",") {
            // multi-assign: a, b = e1, e2
            let mut targets = vec![first];
            while self.eat_op(",") {
                self.skip_eols();
                targets.push(self.parse_expr()?);
            }
            self.expect_op("=")?;
            self.skip_eols();
            let mut values = vec![self.parse_expr()?];
            while self.eat_op(",") {
                self.skip_eols();
                values.push(self.parse_expr()?);
            }
            return Ok(Stmt::MultiAssign { targets, values, line });
        }
        // no-paren command call: print 42, a 5, etc.  A keyword that cannot
        // begin an expression ends the statement instead of starting an
        // argument (mirrors the Python parser): inside brackets EOLs are
        // suppressed, so a call as the last statement of a function literal
        // used as a call argument is followed directly by ``end function``.
        let ends_stmt = match self.peek() {
            Tok::Eol | Tok::Eof => true,
            Tok::Kw(k) => !matches!(
                *k,
                "function" | "new" | "not" | "null" | "true" | "false"
            ),
            _ => false,
        };
        // A no-paren command call is only a call when its argument starts on
        // the line where the head expression ended.  Inside brackets EOLs are
        // suppressed, so without this check the next statement of a function
        // literal used as a call argument (e.g. a GUI handler body) was
        // consumed as the command call's argument.
        let same_line = self.toks[self.pos].line == self.toks[self.pos - 1].line;
        if !ends_stmt && same_line {
            let mut args = vec![self.parse_expr()?];
            while self.eat_op(",") {
                self.skip_eols();
                args.push(self.parse_expr()?);
            }
            return Ok(Stmt::ExprStmt(
                Expr::Call { callee: Box::new(first), args, line },
                line,
            ));
        }
        Ok(Stmt::ExprStmt(first, line))
    }

    fn expect_kw_end(&mut self, what: &str) -> PResult<()> {
        if !self.eat_kw("end") {
            return Err(self.fail(format!("expected 'end {}'", what)));
        }
        // allow "end if", "end while", "end for", "end function"
        match self.peek().clone() {
            Tok::Kw(_) => {
                self.advance();
            }
            Tok::Eol | Tok::Eof => {}
            _ => return Err(self.fail(format!("bad 'end {}' terminator", what))),
        }
        Ok(())
    }

    fn parse_if(&mut self) -> PResult<Stmt> {
        let line = self.line();
        self.advance(); // if
        let mut branches = Vec::new();
        let mut else_body = Vec::new();
        let cond = self.parse_expr()?;
        self.eat_kw("then");
        let body = self.if_body()?;
        self.skip_eols();
        branches.push((cond, body));
        // Chain any number of 'else if' branches.
        while self.is_kw("else") && self.peek2_is_kw("if") {
            self.advance(); // else
            self.advance(); // if
            let c = self.parse_expr()?;
            self.eat_kw("then");
            let b = self.if_body()?;
            self.skip_eols();
            branches.push((c, b));
        }
        if self.is_kw("else") {
            self.advance();
            else_body = self.if_body()?;
            self.skip_eols();
        }
        // A block if always has 'end if'; a single-line if may optionally
        // include one.  Only consume 'end' when it is really 'end if'.
        if self.is_kw("end") && self.peek2_is_kw("if") {
            self.advance();
            self.advance();
        }
        Ok(Stmt::If { branches, else_body, line })
    }

    fn peek2_is_kw(&self, k: &str) -> bool {
        matches!(
            self.toks.get(self.pos + 1).map(|t| &t.tok),
            Some(Tok::Kw(x)) if *x == k
        )
    }

    /// Body of an if/else-if/else branch: block form when a newline follows,
    /// otherwise exactly one statement on the same line.
    fn if_body(&mut self) -> PResult<Vec<Stmt>> {
        if matches!(self.peek(), Tok::Eol) {
            self.skip_eols();
            return self.parse_block(&["else", "end"]);
        }
        if self.is_kw("else") || self.is_kw("end") {
            return Ok(vec![]);
        }
        let s = self.parse_statement()?;
        Ok(vec![s])
    }

    fn parse_for(&mut self) -> PResult<Stmt> {
        let line = self.line();
        self.advance(); // for
        let mut vars = Vec::new();
        loop {
            match self.advance() {
                Tok::Ident(s) => vars.push(s),
                _ => return Err(self.fail("expected variable name after 'for'")),
            }
            if self.eat_op(",") {
                self.skip_eols();
                continue;
            }
            break;
        }
        if !self.eat_kw("in") {
            return Err(self.fail("expected 'in' in for loop"));
        }
        let iter = self.parse_expr()?;
        let body = self.parse_block(&["end"])?;
        self.expect_kw_end("for")?;
        Ok(Stmt::For { vars, iter, body, line })
    }

    // ---- expressions ----

    pub fn parse_expr(&mut self) -> PResult<Expr> {
        self.parse_binary(0)
    }

    fn parse_binary(&mut self, min_prec: u8) -> PResult<Expr> {
        let line = self.line();
        let at_start = self.stmt_start;
        self.stmt_start = false;
        let mut left = self.parse_prefix(line)?;
        loop {
            let op: &'static str = match self.peek() {
                Tok::Kw("or") => "or",
                Tok::Kw("and") => "and",
                Tok::Op { op: o @ ("==" | "!=" | "<" | ">" | "<=" | ">="), .. } => o,
                Tok::Kw("isa") => "isa",
                Tok::Op { op: "-", space: true } if at_start => break,
                Tok::Op { op: o @ ("+" | "-" | "*" | "/" | "%" | "^"), .. } => o,
                _ => break,
            };
            let prec = match op {
                "or" => 1,
                "and" => 2,
                "==" | "!=" | "<" | ">" | "<=" | ">=" | "isa" => 3,
                "+" | "-" => 4,
                "*" | "/" | "%" => 5,
                "^" => 7,
                _ => unreachable!(),
            };
            if prec < min_prec {
                break;
            }
            self.advance();
            // `^` is right-associative: recurse with the same precedence.
            let next_prec = if op == "^" { prec } else { prec + 1 };
            let right = self.parse_binary(next_prec)?;
            left = if matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=" | "isa") {
                // begin/extend a compare chain
                let op2 = if op == "isa" { "isa" } else { op };
                match left {
                    Expr::CompareChain { first, mut ops, .. } => {
                        ops.push((op2, right));
                        Expr::CompareChain { first, ops, line }
                    }
                    other => Expr::CompareChain {
                        first: Box::new(other),
                        ops: vec![(op2, right)],
                        line,
                    },
                }
            } else if op == "isa" {
                Expr::IsA { x: Box::new(left), tt: Box::new(right), line }
            } else {
                Expr::BinOp { op, l: Box::new(left), r: Box::new(right), line }
            };
        }
        Ok(left)
    }

    fn parse_prefix(&mut self, line: u32) -> PResult<Expr> {
        if self.is_kw("not") {
            self.advance();
            let e = self.parse_binary(3)?;
            return Ok(Expr::Not(Box::new(e)));
        }
        if self.is_op("-") {
            self.advance();
            let e = self.parse_binary(6)?;
            return Ok(Expr::UnaryNeg(Box::new(e)));
        }
        if self.is_op("@") {
            self.advance();
            let atom = self.parse_atom(line)?;
            let operand = self.parse_postfix_from(atom, line)?;
            return Ok(Expr::FuncRef { operand: Box::new(operand), line });
        }
        if self.is_kw("new") {
            self.advance();
            let parent = self.parse_binary(6)?;
            let e = Expr::New { parent: Box::new(parent), line };
            return self.parse_postfix_from(e, line);
        }
        let atom = self.parse_atom(line)?;
        self.parse_postfix_from(atom, line)
    }

    fn parse_postfix_from(&mut self, mut e: Expr, line: u32) -> PResult<Expr> {
        loop {
            if self.is_op(".") {
                self.advance();
                let name = match self.advance() {
                    Tok::Ident(s) => s,
                    Tok::Kw(k) => k.to_string(), // allow keyword-ish members? no: keep simple
                    _ => return Err(self.fail("expected member name after '.'")),
                };
                e = Expr::Member { obj: Box::new(e), name, line };
                continue;
            }
            if matches!(self.peek(), Tok::Op { op: "[", space: false }) {
                self.advance();
                // slice vs index
                if self.is_op(":") {
                    self.advance();
                    let to = if self.is_op("]") { None } else { Some(Box::new(self.parse_expr()?)) };
                    self.expect_op("]")?;
                    e = Expr::Slice { obj: Box::new(e), from: None, to, line };
                    continue;
                }
                let first = self.parse_expr()?;
                if self.eat_op(":") {
                    let to = if self.is_op("]") { None } else { Some(Box::new(self.parse_expr()?)) };
                    self.expect_op("]")?;
                    e = Expr::Slice {
                        obj: Box::new(e),
                        from: Some(Box::new(first)),
                        to,
                        line,
                    };
                    continue;
                }
                self.expect_op("]")?;
                e = Expr::Index { obj: Box::new(e), idx: Box::new(first), line };
                continue;
            }
            if matches!(self.peek(), Tok::Op { op: "(", space: false }) {
                self.advance();
                let mut args = Vec::new();
                if !self.is_op(")") {
                    loop {
                        args.push(self.parse_expr()?);
                        if self.eat_op(",") {
                            self.skip_eols();
                            continue;
                        }
                        break;
                    }
                }
                self.expect_op(")")?;
                e = Expr::Call { callee: Box::new(e), args, line };
                continue;
            }
            break;
        }
        Ok(e)
    }

    fn parse_atom(&mut self, line: u32) -> PResult<Expr> {
        match self.peek().clone() {
            Tok::Num(f) => {
                self.advance();
                Ok(Expr::Num(f))
            }
            Tok::Str(s) => {
                self.advance();
                Ok(Expr::Str(s))
            }
            Tok::Kw("null") => {
                self.advance();
                Ok(Expr::Null)
            }
            Tok::Kw("true") => {
                self.advance();
                Ok(Expr::Bool(true))
            }
            Tok::Kw("false") => {
                self.advance();
                Ok(Expr::Bool(false))
            }
            Tok::Kw("function") => self.parse_func_lit(line),
            Tok::Ident(name) => {
                self.advance();
                Ok(Expr::Var { name, line })
            }
            Tok::Op { op: "(", .. } => {
                self.advance();
                self.skip_eols();
                let e = self.parse_expr()?;
                self.expect_op(")")?;
                Ok(e)
            }
            Tok::Op { op: "[", .. } => {
                self.advance();
                self.skip_eols();
                let mut items = Vec::new();
                if !self.is_op("]") {
                    loop {
                        items.push(self.parse_expr()?);
                        self.skip_eols();
                        if self.eat_op(",") {
                            self.skip_eols();
                            if self.is_op("]") {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                }
                self.expect_op("]")?;
                Ok(Expr::ListLit(items))
            }
            Tok::Op { op: "{", .. } => {
                self.advance();
                self.skip_eols();
                let mut pairs = Vec::new();
                while !self.is_op("}") {
                    let key = match self.peek().clone() {
                        Tok::Ident(s) => {
                            self.advance();
                            Expr::Str(s)
                        }
                        Tok::Str(s) => {
                            self.advance();
                            Expr::Str(s)
                        }
                        Tok::Op { op: "[", .. } => {
                            self.advance();
                            let k = self.parse_expr()?;
                            self.expect_op("]")?;
                            k
                        }
                        _ => return Err(self.fail("expected map key")),
                    };
                    self.expect_op(":")?;
                    let v = self.parse_expr()?;
                    pairs.push((key, v));
                    self.skip_eols();
                    if self.eat_op(",") {
                        self.skip_eols();
                        continue;
                    }
                    break;
                }
                self.expect_op("}")?;
                Ok(Expr::MapLit(pairs))
            }
            t => Err(self.fail(format!("unexpected token {:?}", t))),
        }
    }

    fn parse_func_lit(&mut self, line: u32) -> PResult<Expr> {
        self.advance(); // function
        let mut params = Vec::new();
        if self.eat_op("(") {
            if !self.is_op(")") {
                loop {
                    let name = match self.advance() {
                        Tok::Ident(s) => s,
                        _ => return Err(self.fail("expected parameter name")),
                    };
                    let dflt = if self.eat_op("=") {
                        Some(self.parse_expr()?)
                    } else {
                        None
                    };
                    params.push((name, dflt));
                    if self.eat_op(",") {
                        continue;
                    }
                    break;
                }
            }
            self.expect_op(")")?;
        }
        let body = self.parse_block(&["end"])?;
        self.expect_kw_end("function")?;
        Ok(Expr::FuncLit { params, body, line })
    }
}
