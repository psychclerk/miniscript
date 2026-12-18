//! Cross-engine parity: the GUI scripts (demogui.txt, ide.txt,
//! notepad_ide.txt) must build under the native Rust `gui` module exactly
//! as they do under Python's gui.py.
//!
//! Tier 1 (build): runs each script's UI-construction code (everything
//! except the `app.run()` event loop) for real -- catches missing
//! constructors and builder methods called at load time.
//!
//! Tier 2 (probe): statically extracts every method call (`x.y(...)`,
//! `gui.y(...)`, `app.y(...)`) from each script and probes the Rust
//! dispatch for each name, so handler-time gaps (e.g. a button handler
//! calling a method that only Python implements) fail too.
//!
//! Run: cargo test -p ms-gui

use ms_core::interp::Interp;
use ms_core::value::Value;
use std::collections::BTreeSet;

fn repo_root() -> std::path::PathBuf {
    // tests/ -> crates/ms-gui -> crates -> rust -> repo root
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("manifest ancestors")
        .to_path_buf()
}

fn script_source(script: &str) -> String {
    let path = repo_root().join(script);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {}", path.display(), e))
}

fn build(script: &str) -> Result<(), ms_core::error::MsErr> {
    // Strip app.run(): it enters the event loop and needs a display.
    let src = script_source(script)
        .lines()
        .filter(|l| !l.trim_start().starts_with("app.run()"))
        .collect::<Vec<_>>()
        .join("\n");
    let interp = Interp::new();
    ms_gui::install(
        &mut interp.borrow_mut(),
        vec!["msrun".into(), script.to_string()],
    );
    let result = interp.borrow_mut().run(&src);
    result
}

fn expect_builds(script: &str) {
    if let Err(e) = build(script) {
        panic!(
            "{} fails under the Rust gui engine: [{}] {} at line {:?}",
            script, e.code, e.msg, e.line
        );
    }
}

#[test]
fn demogui_builds_under_rust_gui() {
    expect_builds("demogui.txt");
}

#[test]
fn notepad_ide_builds_under_rust_gui() {
    expect_builds("notepad_ide.txt");
}

#[test]
fn ide_builds_under_rust_gui() {
    expect_builds("ide.txt");
}

// ---- tier 2: probe every method name the scripts use ----------------------

/// Methods that enter the event loop, close windows, or block; they cannot
/// be probed headlessly. Everything else must exist in the dispatch.
const SKIP: &[&str] = &["run", "quit", "exit", "close", "showModal", "endModal"];

/// The Python-side API surface we are checking parity against: every public
/// module function, UPPER_CASE constant, and widget method defined in
/// gui.py. Only names in this set are probed -- os/subprocess/string/list
/// members used by the IDE scripts come from the bridge or ms-core, not
/// from the gui layer.
fn python_gui_api() -> BTreeSet<String> {
    let src = script_source("gui.py");
    let mut out = BTreeSet::new();
    for line in src.lines() {
        let t = line.trim();
        // module functions and methods: def name(...)
        if let Some(rest) = t.strip_prefix("def ") {
            if let Some(name) = rest.split('(').next() {
                if !name.starts_with('_') {
                    out.insert(name.to_string());
                }
            }
        }
        // methods inside classes are indented `def name(self...)`
        if t.starts_with("def ") {
            if let Some(name) = t[4..].split('(').next() {
                if !name.starts_with('_') {
                    out.insert(name.to_string());
                }
            }
        }
        // UPPER_CASE constants
        if let Some(eq) = t.find(" = ") {
            let lhs = t[..eq].trim();
            if !lhs.is_empty()
                && lhs.chars().all(|c| c.is_ascii_uppercase() || c == '_')
                && !lhs.starts_with('_')
            {
                out.insert(lhs.to_string());
            }
        }
        // class names are not API
        out.remove("class");
    }
    out
}

/// Strip MiniScript comments (`// ...`) so names in prose don't count.
fn without_comments(src: &str) -> String {
    src.lines()
        .map(|l| match l.find("//") {
            Some(i) => &l[..i],
            None => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Extract called member names: `recv.name(` for any receiver, plus
/// `gui.name` / `app.name` member references (constants, sub-objects).
fn called_names(src: &str) -> BTreeSet<String> {
    let src = without_comments(src);
    let b: Vec<char> = src.chars().collect();
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '.' {
            // scan an identifier after the dot
            let start = i + 1;
            let mut j = start;
            while j < b.len() && (b[j].is_alphanumeric() || b[j] == '_') {
                j += 1;
            }
            if j > start {
                let name: String = b[start..j].iter().collect();
                // receiver must look like an identifier end or ']'/')'
                let ok_recv = i > 0
                    && (b[i - 1].is_alphanumeric()
                        || b[i - 1] == '_'
                        || b[i - 1] == ']'
                        || b[i - 1] == ')');
                if ok_recv {
                    // method call if followed by '('
                    let mut k = j;
                    while k < b.len() && b[k].is_whitespace() {
                        k += 1;
                    }
                    if k < b.len() && b[k] == '(' {
                        out.insert(name);
                    } else if name == "gui" || name == "app" {
                        // gui.CONST / app.sub -- scan the member after this dot
                        let mut m = k;
                        while m < b.len() && (b[m].is_alphanumeric() || b[m] == '_') {
                            m += 1;
                        }
                        if m > k {
                            out.insert(b[k..m].iter().collect::<String>());
                        }
                    }
                }
            }
        }
        i += 1;
    }
    out
}

fn is_missing_msg(msg: &str) -> bool {
    msg.contains("no method")
        || msg.contains("no member")
        || msg.contains("no function")
        || msg.contains("unknown member")
}

/// Does `name` exist as a method/member on `recv`? Resolves the member the
/// same way the interpreter does (get_member, then call the bound method
/// with dummy null arguments): any error OTHER than "no method/member/
/// function" proves the name is implemented (arity/type errors are fine).
fn name_missing(interp: &mut Interp, recv: &Value, name: &str) -> bool {
    let member = match recv {
        Value::Foreign(h) => h.get_member(interp, name),
        _ => return false,
    };
    let callee = match member {
        Ok(v) => v,
        Err(ms_core::error::Signal::Err(e)) => return is_missing_msg(&e.msg),
        Err(_) => return false,
    };
    match callee {
        Value::Foreign(h) => match h.call(interp, vec![Value::Null, Value::Null, Value::Null]) {
            Ok(_) => false,
            Err(ms_core::error::Signal::Err(e)) => is_missing_msg(&e.msg),
            Err(_) => false,
        },
        _ => false,
    }
}

#[test]
fn every_script_method_exists_in_rust_gui() {
    let py_api = python_gui_api();
    for script in ["demogui.txt", "ide.txt", "notepad_ide.txt"] {
        let names = called_names(&script_source(script));
        // Only gui-layer names: those gui.py itself implements.
        let names: Vec<String> = names
            .into_iter()
            .filter(|n| py_api.contains(n))
            .collect();
        let interp = Interp::new();
        ms_gui::install(
            &mut interp.borrow_mut(),
            vec!["msrun".into(), script.to_string()],
        );

        let gui_mod = {
            let it = interp.borrow();
            it.native_modules.get("gui").cloned()
        }
        .expect("gui module installed");

        // Probe receivers: the gui module (its member resolution returns
        // bound factory methods), its app object, and instances of a frame,
        // menu bar and status bar. A name is implemented if ANY receiver
        // accepts it.
        let mk = |it: &mut Interp, recv: &Value, name: &str, args: Vec<Value>| -> Option<Value> {
            match recv {
                Value::Foreign(h) => h.get_member(it, name).ok().and_then(|m| match m {
                    Value::Foreign(mh) => mh.call(it, args).ok(),
                    other => Some(other),
                }),
                _ => None,
            }
        };
        let (app_obj, widget, menubar, statusbar) = {
            let mut it = interp.borrow_mut();
            let app_obj = mk(&mut it, &gui_mod, "app", vec![]);
            let widget = mk(
                &mut it,
                &gui_mod,
                "frame",
                vec![Value::str("t"), Value::num(100.0), Value::num(80.0)],
            );
            let menubar = match &widget {
                Some(w) => mk(&mut it, &gui_mod, "menuBar", vec![w.clone()]),
                None => None,
            };
            let statusbar = match &widget {
                Some(w) => mk(&mut it, &gui_mod, "statusBar", vec![w.clone()]),
                None => None,
            };
            (app_obj, widget, menubar, statusbar)
        };

        let mut missing = Vec::new();
        for name in &names {
            if SKIP.contains(&name.as_str()) {
                continue;
            }
            let receivers = [
                Some(&gui_mod),
                app_obj.as_ref(),
                widget.as_ref(),
                menubar.as_ref(),
                statusbar.as_ref(),
            ];
            let mut found = false;
            for recv in receivers.into_iter().flatten() {
                let mut it = interp.borrow_mut();
                if !name_missing(&mut it, recv, name) {
                    found = true;
                    break;
                }
            }
            if !found {
                missing.push(name.clone());
            }
        }
        assert!(
            missing.is_empty(),
            "{} uses methods not implemented by the Rust gui engine: {}",
            script,
            missing.join(", ")
        );
    }
}
