//! Cross-engine parity: the GUI scripts (demogui.txt, ide.txt,
//! notepad_ide.txt) must build under the native Rust `gui` module exactly
//! as they do under Python's gui.py. `app.run()` opens the event loop and
//! needs a display, so it is stripped; everything else -- frame, panels,
//! sizers, every widget constructor and every builder/geometry method the
//! scripts call at load time (including frame.center()) -- runs for real
//! here, so any missing member, wrong arity, or type mismatch in the Rust
//! engine fails the test.
//!
//! Run: cargo test -p ms-gui

use ms_core::interp::Interp;

fn repo_root() -> std::path::PathBuf {
    // tests/ -> crates/ms-gui -> crates -> rust -> repo root
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("manifest ancestors")
        .to_path_buf()
}

/// Load a repo-root GUI script and run its UI-construction code (everything
/// except the app.run() event loop) through the Rust gui module.
fn build(script: &str) -> Result<(), ms_core::error::MsErr> {
    let path = repo_root().join(script);
    let src = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {}", path.display(), e));
    let src = src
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
