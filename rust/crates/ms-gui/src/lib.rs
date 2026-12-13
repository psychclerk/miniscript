//! Native Rust GUI for MiniScript: a retained widget tree rendered by
//! egui/eframe, exposed to scripts as the wx-style `gui` module.

mod app;
mod objects;
mod state;

pub use state::SharedState;

use ms_core::interp::Interp;
use std::cell::RefCell;
use std::rc::Rc;

/// Register the native `gui` module into the interpreter's module table.
pub fn install(interp: &mut Interp) {
    let st: SharedState = Rc::new(RefCell::new(state::GuiState::new()));
    let m = ms_core::value::Value::Foreign(Rc::new(objects::GuiModule { st }));
    interp.native_modules.insert("gui".to_string(), m);
}
