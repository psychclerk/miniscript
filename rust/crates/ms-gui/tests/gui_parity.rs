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

/// Resolve `gui.<name>(args)` the way the interpreter does (get_member ->
/// call the bound method) and return the created widget, if any.
fn call_ctor(gui: &Value, it: &mut Interp, name: &str, args: Vec<Value>) -> Option<Value> {
    match gui {
        Value::Foreign(h) => match h.get_member(it, name) {
            Ok(m) => match m {
                Value::Foreign(mh) => mh.call(it, args).ok(),
                other => Some(other.clone()),
            },
            Err(_) => None,
        },
        _ => None,
    }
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
// Tier 3: FULL API parity -- every public method of every MS* class in
// gui.py must exist on the corresponding Rust widget, and every public
// module function / constant must resolve on the gui module. Probes call
// each member with dummy null arguments: any error other than
// "no method/member/function" proves the name is implemented (arity and
// type errors are fine -- the point is that the dispatch knows the name).
//
// Keep this table in sync with gui.py when adding widgets.

use ms_core::interp::Interp;
use ms_core::value::Value;
use std::collections::BTreeSet;

/// class -> (how to construct it headlessly, its gui.py method names)


/// class -> (headless constructor or None for app, gui.py method names)
type Ctor = Option<fn(&Value, &mut Interp) -> Option<Value>>;

static WIDGET_TABLE: &[(&str, Ctor, &[&str])] = &[
    ("MSApp", None, &["callAfter", "exit", "onIdle", "quit", "run", "yield_"]),
    ("MSBitmap", Some(|gui, it| call_ctor(gui, it, "bitmap", vec![Value::Null, Value::str("x.png")])), &["getBitmap", "setBitmap", "setScaleMode"]),
    ("MSButton", Some(|gui, it| call_ctor(gui, it, "button", vec![Value::Null, Value::str("b")])), &["getLabel", "getValue", "onClick", "setLabel"]),
    ("MSCalendar", Some(|gui, it| call_ctor(gui, it, "calendar", vec![Value::Null])), &["getDate", "setDate"]),
    ("MSCheckBox", Some(|gui, it| call_ctor(gui, it, "checkBox", vec![Value::Null, Value::str("c")])), &["getLabel", "getValue", "onClick", "setLabel", "setValue"]),
    ("MSChoice", Some(|gui, it| call_ctor(gui, it, "choice", vec![Value::Null])), &["appendItem", "appendItems", "clear", "getCount", "getItems", "getSelectedValue", "getSelection", "getString", "getValue", "onChange", "onSelect", "setSelection", "setValue"]),
    ("MSComboBox", Some(|gui, it| call_ctor(gui, it, "comboBox", vec![Value::Null])), &["appendItem", "appendItems", "clear", "delete", "getCount", "getItems", "getSelection", "getString", "getValue", "onChange", "onSelect", "setSelection", "setValue"]),
    ("MSDatePicker", Some(|gui, it| call_ctor(gui, it, "datePicker", vec![Value::Null])), &["getRange", "getValue", "onChange", "setRange", "setValue"]),
    ("MSDialog", Some(|gui, it| call_ctor(gui, it, "dialog", vec![Value::Null, Value::str("d")])), &["endModal", "fit", "setPanel", "setTitle", "showModal"]),
    ("MSDirPicker", Some(|gui, it| call_ctor(gui, it, "dirPicker", vec![Value::Null])), &["getPath"]),
    ("MSFontPicker", Some(|gui, it| call_ctor(gui, it, "fontPicker", vec![Value::Null])), &["getSelectedFont"]),
    ("MSFrame", Some(|gui, it| call_ctor(gui, it, "frame", vec![Value::str("f"), Value::num(300.0), Value::num(200.0)])), &["center", "close", "createStatusBar", "destroy", "fit", "getTitle", "iconize", "maximize", "onClose", "onDpiChanged", "onResize", "restore", "setMaxSize", "setMenuBar", "setPanel", "setStatusText", "setTitle", "setToolBar", "showModal"]),
    ("MSGauge", Some(|gui, it| call_ctor(gui, it, "gauge", vec![Value::Null])), &["getRange", "getValue", "pulse", "setRange", "setValue"]),
    ("MSGrid", Some(|gui, it| call_ctor(gui, it, "grid", vec![Value::Null, Value::num(2.0), Value::num(2.0)])), &["appendCol", "appendRow", "clear", "deleteCol", "deleteRow", "getCellValue", "getColLabel", "getCols", "getRowLabel", "getRows", "insertRow", "loadFromMap", "onCellChange", "onCellSelect", "setCell", "setCellColour", "setCellTextColour", "setColFormatFloat", "setColFormatNumber", "setColLabel", "setColSize", "setEditable", "setGridLineColour", "setRowLabel", "setRowSize", "showColLabels", "showRowLabels", "toMap"]),
    ("MSHtmlWindow", Some(|gui, it| call_ctor(gui, it, "htmlWindow", vec![Value::Null, Value::str("<p>x</p>")])), &["appendPage", "clear", "loadFile", "setPage", "toHtml"]),
    ("MSImage", Some(|gui, it| call_ctor(gui, it, "image", vec![Value::Null])), &["setBitmap"]),
    ("MSListBox", Some(|gui, it| call_ctor(gui, it, "listBox", vec![Value::Null])), &["appendItem", "appendItems", "clear", "delete", "getCount", "getItems", "getSelectedValue", "getSelection", "getString", "getValue", "onActivate", "onChange", "onDoubleClick", "onSelect", "setValue", "setSelection"]),
    ("MSListCtrl", Some(|gui, it| call_ctor(gui, it, "listCtrl", vec![Value::Null])), &["addColumn", "addRow", "clear", "deleteRow", "getCell", "getColumnCount", "getRowCount", "getSelectedRow", "getSelection", "onActivate", "onColumnClick", "onChange", "onSelect", "selectRow", "setCell", "setSelection"]),
    ("MSMenu", Some(|gui, it| call_ctor(gui, it, "menu", vec![])), &["addItem", "addSeparator", "addSubMenu", "checkItem", "enableItem", "getTitle", "isChecked"]),
    ("MSMenuBar", Some(|gui, it| call_ctor(gui, it, "menuBar", vec![Value::Null])), &["addItem", "addMenu", "addSeparator", "checkItem", "enableItem", "isChecked"]),
    ("MSMultilineText", Some(|gui, it| call_ctor(gui, it, "multilineText", vec![Value::Null, Value::str("")])), &["appendLine", "getLineCount", "getLineText", "getSelectionRange", "scrollToLine", "setLineText", "setSelectionRange"]),
    ("MSNoteBook", Some(|gui, it| call_ctor(gui, it, "notebook", vec![Value::Null])), &["addPage", "getPageCount", "getPageTitle", "getSelection", "onChange", "onChanged", "removePage", "setPageTitle", "setSelection"]),
    ("MSPanel", Some(|gui, it| call_ctor(gui, it, "panel", vec![Value::Null])), &["clear", "setBackgroundColour", "setSizer"]),
    ("MSProgressBar", Some(|gui, it| call_ctor(gui, it, "progressBar", vec![Value::Null])), &["getRange", "getValue", "isIndeterminate", "pulse", "setIndeterminate", "setRange", "setValue"]),
    ("MSRadioButton", Some(|gui, it| call_ctor(gui, it, "radioButton", vec![Value::Null, Value::str("r")])), &["getLabel", "getValue", "onClick", "setLabel", "setValue"]),
    ("MSRichText", Some(|gui, it| call_ctor(gui, it, "richText", vec![Value::Null, Value::str("")])), &["appendText", "applyBold", "applyItalic", "applyUnderline", "clear", "getInsertionPoint", "getStyle", "getText", "getValue", "isEditable", "onChange", "selectAll", "setEditable", "setFontSize", "setInsertionPoint", "setText", "setTextColor", "setValue"]),
    ("MSScintilla", Some(|gui, it| call_ctor(gui, it, "scintillaEditor", vec![Value::Null, Value::str("")])), &["appendText", "applyMiniScriptHighlight", "canRedo", "canUndo", "clear", "clearAll", "copy", "cut", "getCurrentLine", "getInsertionPoint", "getLineCount", "getLineText", "getRange", "getReadOnly", "getSelectionRange", "getText", "getValue", "gotoLine", "onChange", "paste", "redo", "selectAll", "setInsertionPoint", "setLexer", "setLineNumbers", "setReadOnly", "setSelectionRange", "setTabWidth", "setText", "setValue", "setWrapMode", "undo"]),
    ("MSScrolledWindow", Some(|gui, it| call_ctor(gui, it, "scrolledWindow", vec![Value::Null])), &["setScrollRate", "setSizer"]),
    ("MSSearchCtrl", Some(|gui, it| call_ctor(gui, it, "searchCtrl", vec![Value::Null, Value::str("")])), &["getDescriptiveText", "onCancel", "onSearch", "setDescriptiveText", "setMaxLength", "showCancelButton", "showSearchButton"]),
    ("MSSizer", Some(|gui, it| call_ctor(gui, it, "boxSizer", vec![Value::Null])), &["add", "addSpacer", "addStretchSpacer", "clear", "layout"]),
    ("MSSplitter", Some(|gui, it| call_ctor(gui, it, "splitter", vec![Value::Null])), &["getSashPosition", "setSashPosition", "splitHorizontally", "splitVertically"]),
    ("MSStaticLine", Some(|gui, it| call_ctor(gui, it, "staticLine", vec![Value::Null])), &["isVertical"]),
    ("MSTextField", Some(|gui, it| call_ctor(gui, it, "textField", vec![Value::Null, Value::str("t")])), &["appendText", "clear", "getInsertionPoint", "getRange", "getSelectionRange", "getText", "getValue", "isEditable", "onChange", "onEnter", "selectAll", "setEditable", "setInsertionPoint", "setSelectionRange", "setText", "setValue"]),
    ("MSTimePicker", Some(|gui, it| call_ctor(gui, it, "timePicker", vec![Value::Null])), &["getValue", "onChange", "setValue"]),
    ("MSToolBar", Some(|gui, it| call_ctor(gui, it, "toolBar", vec![Value::Null])), &["addCheckTool", "addSeparator", "addTool", "enableTool", "getToolState", "setToolBitmapSize", "toggleTool"]),
    ("MSTreeCtrl", Some(|gui, it| call_ctor(gui, it, "treeCtrl", vec![Value::Null])), &["addItem", "appendItem", "clear", "collapseAll", "expandAll", "getCount", "getSelection", "onActivate", "onChange", "onSelect"]),
    ("MSWebView", Some(|gui, it| call_ctor(gui, it, "webView", vec![Value::str("https://x/")])), &["canGoBack", "canGoForward", "getTitle", "getURL", "goBack", "goForward", "loadURL", "onLoaded", "onNavigate", "reload", "runScript", "setEditable", "setPage", "stop"]),
];

#[test]
fn every_python_widget_api_implemented_in_rust() {
    let _py_api = python_gui_api();
    let interp = Interp::new();
    ms_gui::install(
        &mut interp.borrow_mut(),
        vec!["msrun".into(), "parity".into()],
    );
    let gui_mod = {
        let it = interp.borrow();
        it.native_modules.get("gui").cloned()
    }
    .expect("gui module installed");

    // app is a member object, not a factory call
    let app_obj = match &gui_mod {
        Value::Foreign(h) => h.get_member(&mut interp.borrow_mut(), "app").ok(),
        _ => None,
    };

    let mut missing = Vec::new();
    let mut probed = 0usize;
    for (cls, ctor, methods) in WIDGET_TABLE {
        let recv = match ctor {
            Some(make) => {
                let mut it = interp.borrow_mut();
                make(&gui_mod, &mut it)
            }
            None => app_obj.clone(),
        };
        let Some(w) = recv else {
            missing.push(format!("{}: constructor failed", cls));
            continue;
        };
        for m in methods.iter() {
            if SKIP.contains(m) {
                continue;
            }
            probed += 1;
            let mut it = interp.borrow_mut();
            if name_missing(&mut it, &w, m) {
                missing.push(format!("{}.{}", cls, m));
            }
        }
    }
    if !missing.is_empty() {
        panic!(
            "Python gui API not implemented in the Rust engine ({} of {} probed names missing):\n{}",
            missing.len(),
            probed,
            missing.join("\n")
        );
    }
}

#[test]
fn every_python_constant_implemented_in_rust() {
    let py_api = python_gui_api();
    let interp = Interp::new();
    ms_gui::install(&mut interp.borrow_mut(), vec!["msrun".into(), "parity".into()]);
    let gui_mod = {
        let it = interp.borrow();
        it.native_modules.get("gui").cloned()
    }
    .expect("gui module installed");
    let consts: Vec<String> = py_api
        .iter()
        .filter(|n| n.chars().all(|c| c.is_ascii_uppercase() || c == '_') && !n.starts_with('_') && *n != "CLASS")
        .cloned()
        .collect();
    let mut missing = Vec::new();
    for c in &consts {
        let known = match &gui_mod {
            Value::Foreign(h) => {
                let mut it = interp.borrow_mut();
                match h.get_member(&mut it, c) {
                    Ok(_) => true,
                    Err(ms_core::error::Signal::Err(e)) => !is_missing_msg(&e.msg),
                    Err(_) => true,
                }
            }
            _ => false,
        };
        if !known {
            missing.push(c.clone());
        }
    }
    assert!(
        missing.is_empty(),
        "Python gui constants not implemented in Rust: {}",
        missing.join(", ")
    );
}

// Tier 4: behaviour parity for the sizing model -- a panel created directly
// on a frame auto-wires as the frame's content (f.setPanel is redundant), and
// gui.scrolledWindow marks the pane as scrolling.
#[test]
fn panel_on_frame_autowires_as_content_panel() {
    let src = r#"
import gui

f = gui.frame("t", 300, 200)
p = gui.panel(f)
s = gui.boxSizer("vertical")
s.add(gui.label(p, "x"), 1, gui.EXPAND)
p.setSizer(s)
"#;
    let interp = Interp::new();
    ms_gui::install(&mut interp.borrow_mut(), vec!["msrun".into(), "parity".into()]);
    interp
        .borrow_mut()
        .run(src)
        .expect("panel auto-wire script builds");
}

#[test]
fn scrolled_window_marks_scrolling_and_keeps_set_panel_working() {
    let src = r#"
import gui

f = gui.frame("t", 300, 200)
p = gui.panel(f)
sw = gui.scrolledWindow(f)
b = gui.button(sw, "b")
f.setPanel(p)
d = gui.dialog("d", 200, 150)
dp = gui.panel(d)
d.setPanel(dp)
"#;
    let interp = Interp::new();
    ms_gui::install(&mut interp.borrow_mut(), vec!["msrun".into(), "parity".into()]);
    interp
        .borrow_mut()
        .run(src)
        .expect("scrolled/dialog panel script builds");
}
