//! Tokenizer for the MiniScript dialect: `//` comments, `"..."` strings
//! with `""` doubling and backslash escapes, numbers, identifiers, and
//! newline-sensitive statement separation.

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Kw(&'static str),
    Op { op: &'static str, space: bool },
    Eol,
    Eof,
}

pub const KEYWORDS: &[&str] = &[
    "if", "then", "else", "end", "function", "return", "for", "in", "while",
    "break", "continue", "and", "or", "not", "null", "true", "false",
    "import", "from", "as", "isa", "new", "is",
];

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

pub struct LexErr {
    pub msg: String,
    pub line: u32,
}

pub fn lex(src: &str) -> Result<Vec<Token>, LexErr> {
    let mut out = Vec::new();
    let chars: Vec<char> = src.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    let mut line = 1u32;
    let mut at_line_start = true;
    let mut sp = false;
    let mut depth: i32 = 0;

    while i < n {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
            // Collapse blank lines; emit single Eol per statement break.
            // Suppress EOL inside brackets (implicit line continuation).
            if !at_line_start && depth == 0 {
                out.push(Token { tok: Tok::Eol, line: line - 1 });
            sp = false;
            }
            at_line_start = true;
            continue;
        }
        if c == ' ' || c == '\t' || c == '\r' {
            sp = true;
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < n && chars[i + 1] == '/' {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            sp = true;
            continue;
        }
        at_line_start = false;

        if c == '"' {
            let (s, ni) = lex_string(&chars, i, line)?;
            out.push(Token { tok: Tok::Str(s), line });
            sp = false;
            i = ni;
            continue;
        }
        if c.is_ascii_digit()
            || (c == '.' && i + 1 < n && chars[i + 1].is_ascii_digit())
        {
            let (f, ni, lit) = lex_number(&chars, i);
            out.push(Token { tok: Tok::Num(f), line });
            sp = false;
            let _ = lit;
            i = ni;
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < n && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if word == "elseif" {
                out.push(Token { tok: Tok::Kw("else"), line });
                out.push(Token { tok: Tok::Kw("if"), line });
            sp = false;
            } else if let Some(k) = KEYWORDS.iter().find(|k| **k == word) {
                out.push(Token { tok: Tok::Kw(k), line });
            sp = false;
            } else {
                out.push(Token { tok: Tok::Ident(word), line });
            sp = false;
            }
            continue;
        }
        // operators (longest match first)
        const OPS: &[&str] = &[
            "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", "^=", "+", "-",
            "*", "/", "%", "^", "<", ">", "=", "(", ")", "[", "]", "{", "}",
            ",", ".", ":", ";", "@",
        ];
        let mut matched = false;
        for op in OPS {
            let oc: Vec<char> = op.chars().collect();
            if i + oc.len() <= n && chars[i..i + oc.len()] == oc[..] {
                match *op {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => {
                        if depth > 0 {
                            depth -= 1;
                        }
                    }
                    _ => {}
                }
                if *op == ";" {
                    // ';' is an end-of-statement separator, treated as EOL.
                    out.push(Token { tok: Tok::Eol, line });
                } else {
                    out.push(Token { tok: Tok::Op { op, space: sp }, line });
                }
                sp = false;
                i += oc.len();
                matched = true;
                break;
            }
        }
        if !matched {
            return Err(LexErr {
                msg: format!("unexpected character '{}'", c),
                line,
            });
        }
    }
    if !out.is_empty() && !matches!(out.last().unwrap().tok, Tok::Eol) {
        out.push(Token { tok: Tok::Eol, line });
    }
    out.push(Token { tok: Tok::Eof, line });
    Ok(out)
}

fn lex_string(chars: &[char], mut i: usize, line: u32) -> Result<(String, usize), LexErr> {
    let n = chars.len();
    i += 1; // skip opening quote
    let mut s = String::new();
    while i < n {
        let c = chars[i];
        if c == '"' {
            if i + 1 < n && chars[i + 1] == '"' {
                s.push('"');
                i += 2;
                continue;
            }
            return Ok((s, i + 1));
        }
        if c == '\\' && i + 1 < n {
            let e = chars[i + 1];
            match e {
                'n' => s.push('\n'),
                't' => s.push('\t'),
                'r' => s.push('\r'),
                '\\' => s.push('\\'),
                '"' => s.push('"'),
                '0' => s.push('\0'),
                other => {
                    s.push('\\');
                    s.push(other);
                }
            }
            i += 2;
            continue;
        }
        if c == '\n' {
            return Err(LexErr {
                msg: "unterminated string".to_string(),
                line,
            });
        }
        s.push(c);
        i += 1;
    }
    Err(LexErr { msg: "unterminated string".to_string(), line })
}

fn lex_number(chars: &[char], i: usize) -> (f64, usize, String) {
    let n = chars.len();
    let start = i;
    let mut j = i;
    while j < n && chars[j].is_ascii_digit() {
        j += 1;
    }
    if j < n && chars[j] == '.' && j + 1 < n && chars[j + 1].is_ascii_digit() {
        j += 1;
        while j < n && chars[j].is_ascii_digit() {
            j += 1;
        }
    }
    if j < n && (chars[j] == 'e' || chars[j] == 'E') {
        let mut k = j + 1;
        if k < n && (chars[k] == '+' || chars[k] == '-') {
            k += 1;
        }
        if k < n && chars[k].is_ascii_digit() {
            k += 1;
            while k < n && chars[k].is_ascii_digit() {
                k += 1;
            }
            j = k;
        }
    }
    let lit: String = chars[start..j].iter().collect();
    let f: f64 = lit.parse().unwrap_or(0.0);
    (f, j, lit)
}
