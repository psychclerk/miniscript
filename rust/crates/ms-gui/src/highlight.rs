//! MiniScript syntax highlighting for the code editor: a lightweight
//! tokenizer that turns plain text into colored `LayoutJob` sections for
//! egui's TextEdit custom layouter. Mirrors the ms-core lexer rules
//! (`//` comments, `"..."` strings with `""` doubling and backslash
//! escapes, leading-dot and exponent numbers).

use eframe::egui;
use egui::text::LayoutJob;
use egui::text::TextWrapping;
use egui::{Color32, FontId, TextFormat, Ui};
use std::ops::Range;
use std::sync::Arc;

const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elseif", "end", "function", "return", "for", "in",
    "while", "break", "continue", "and", "or", "not", "null", "true", "false",
    "import", "from", "as", "isa", "new", "is",
];

const BUILTINS: &[&str] = &[
    "abs", "acos", "asin", "atan", "atan2", "ceil", "char", "code", "floor",
    "indexOf", "input", "insert", "join", "len", "list", "log", "lower",
    "map", "pop", "pow", "print", "pull", "push", "range", "replace",
    "round", "shuffle", "sign", "slice", "sort", "split", "sqrt", "str",
    "sum", "time", "upper",
];

struct Palette {
    keyword: Color32,
    builtin: Color32,
    string: Color32,
    number: Color32,
    comment: Color32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            keyword: Color32::from_rgb(197, 134, 192),
            builtin: Color32::from_rgb(220, 220, 170),
            string: Color32::from_rgb(206, 145, 120),
            number: Color32::from_rgb(181, 206, 168),
            comment: Color32::from_rgb(106, 153, 85),
        }
    } else {
        Palette {
            keyword: Color32::from_rgb(175, 0, 219),
            builtin: Color32::from_rgb(121, 94, 38),
            string: Color32::from_rgb(163, 21, 21),
            number: Color32::from_rgb(9, 134, 88),
            comment: Color32::from_rgb(0, 128, 0),
        }
    }
}

/// Lay out `text` as a syntax-highlighted galley for a code editor.
pub fn layout(ui: &Ui, text: &str, wrap_width: f32) -> Arc<egui::Galley> {
    let font_id = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Monospace)
        .cloned()
        .unwrap_or_else(|| FontId::monospace(14.0));
    let mut job = build_job(
        text,
        font_id,
        ui.visuals().text_color(),
        palette(ui.visuals().dark_mode),
    );
    job.wrap = if wrap_width.is_finite() {
        TextWrapping::wrap_at_width(wrap_width)
    } else {
        TextWrapping::no_max_width()
    };
    ui.fonts(|f| f.layout_job(job))
}

fn build_job(text: &str, font_id: FontId, default: Color32, p: Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let byte_of: Vec<usize> = text
        .char_indices()
        .map(|(b, _)| b)
        .chain(std::iter::once(text.len()))
        .collect();
    let n = byte_of.len() - 1;
    let push = |job: &mut LayoutJob, r: Range<usize>, color: Color32| {
        if r.start >= r.end {
            return;
        }
        let s = &text[byte_of[r.start]..byte_of[r.end]];
        job.append(s, 0.0, TextFormat::simple(font_id.clone(), color));
    };
    let mut cur = 0usize;
    for (range, color) in sections(text, &p) {
        push(&mut job, cur..range.start, default);
        push(&mut job, range.clone(), color);
        cur = range.end;
    }
    push(&mut job, cur..n, default);
    job
}

fn sections(text: &str, p: &Palette) -> Vec<(Range<usize>, Color32)> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out: Vec<(Range<usize>, Color32)> = Vec::new();
    let mut i = 0usize;
    while i < n {
        let c = chars[i];
        if c == '/' && i + 1 < n && chars[i + 1] == '/' {
            let start = i;
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            out.push((start..i, p.comment));
            continue;
        }
        if c == '"' {
            let start = i;
            i += 1;
            while i < n {
                if chars[i] == '\\' && i + 1 < n {
                    i += 2;
                    continue;
                }
                if chars[i] == '"' {
                    if i + 1 < n && chars[i + 1] == '"' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                if chars[i] == '\n' {
                    break;
                }
                i += 1;
            }
            out.push((start..i, p.string));
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && i + 1 < n && chars[i + 1].is_ascii_digit()) {
            let start = i;
            while i < n && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i < n && chars[i] == '.' && i + 1 < n && chars[i + 1].is_ascii_digit() {
                i += 1;
                while i < n && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < n && (chars[i] == 'e' || chars[i] == 'E') {
                let mut k = i + 1;
                if k < n && (chars[k] == '+' || chars[k] == '-') {
                    k += 1;
                }
                if k < n && chars[k].is_ascii_digit() {
                    k += 1;
                    while k < n && chars[k].is_ascii_digit() {
                        k += 1;
                    }
                    i = k;
                }
            }
            out.push((start..i, p.number));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < n && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            // Plain identifiers stay out of the section list: build_job's
            // default-color gap fill covers them (a transparent section
            // would render the text invisibly).
            let word: String = chars[start..i].iter().collect();
            if KEYWORDS.contains(&word.as_str()) {
                out.push((start..i, p.keyword));
            } else if BUILTINS.contains(&word.as_str()) {
                out.push((start..i, p.builtin));
            }
            continue;
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<Color32> {
        let p = palette(true);
        sections(text, &p)
            .into_iter()
            .map(|(_, c)| c)
            .collect()
    }

    #[test]
    fn classifies_tokens() {
        let p = palette(true);
        let got = kinds("// note\nprint \"a\"\"b\" 1.5e3 if elseif x");
        assert_eq!(got[0], p.comment);
        assert!(got.contains(&p.builtin));
        assert!(got.contains(&p.string));
        assert!(got.contains(&p.number));
        assert!(got.iter().filter(|c| **c == p.keyword).count() == 2);
    }

    #[test]
    fn string_doubling_and_escapes() {
        let p = palette(true);
        let got = sections("\"a\\\"b\" \"c\"\"d\" z", &p);
        assert_eq!(got.len(), 2);
        assert_eq!(got[1].0.start, 7);
    }

    #[test]
    fn plain_identifiers_are_gaps_not_transparent() {
        let p = palette(true);
        let got = sections("scriptDir = \"\"", &p);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, 12..14);
        assert_ne!(got[0].1, Color32::TRANSPARENT);
    }
}
