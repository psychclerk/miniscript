//! Native Rust GUI for MiniScript: a retained widget tree rendered by
//! egui/eframe, exposed to scripts as the wx-style `gui` module, plus
//! native stand-ins for the Python-bridge modules (`sys`, `os`,
//! `subprocess`, `builtins`, `tempfile`).

pub mod bridge;
pub mod highlight;

mod app;
mod objects;
mod state;

pub use state::SharedState;

use ms_core::interp::Interp;
use std::cell::RefCell;
use std::rc::Rc;

/// Register the native bridge modules (`sys`, `os`, `subprocess`,
/// `builtins`, `tempfile`).  `argv` mirrors CPython's `sys.argv`:
/// `[interpreter, script, extra args...]`.
pub fn install_bridge(interp: &mut Interp, argv: Vec<String>) {
    bridge::install(interp, argv);
}

/// Register the bridge modules and the native `gui` module.
pub fn install(interp: &mut Interp, argv: Vec<String>) {
    install_bridge(interp, argv);
    let st: SharedState = Rc::new(RefCell::new(state::GuiState::new()));
    let m = ms_core::value::Value::Foreign(Rc::new(objects::GuiModule { st }));
    interp.native_modules.insert("gui".to_string(), m);
}

/// Show a fatal-error dialog so crashes and GUI failures are visible even
/// when the process was launched without a console (e.g. double-clicked on
/// Windows, where stderr goes nowhere).  A no-op on Linux, where msrun is
/// always run from a terminal.
pub fn show_error_dialog(msg: &str) {
    #[cfg(all(not(target_os = "linux"), feature = "native-dialogs"))]
    {
        rfd::MessageDialog::new()
            .set_title("msrun")
            .set_description(msg)
            .show();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = msg;
    }
}
