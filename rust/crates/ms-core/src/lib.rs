//! MiniScript-in-Rust: a native implementation of the MiniScript dialect
//! used by miniscript.py / mscompiler.py in this repository.
//!
//! Semantics are ported 1:1 from `mscompiler.py`'s runtime prelude (which
//! itself was verified byte-identical against the Python interpreter):
//! end-inclusive slices/ranges, null-numeric arithmetic, probabilistic
//! numeric `and`/`or`/`not`, prototype-chain maps via `new`, auto-invoke of
//! bare function reads, MiniScript float formatting, and a Mersenne-Twister
//! `rnd` matching CPython's seeding so programs produce identical output.
//!
//! Host applications can attach native (Rust) objects and modules via
//! [`Value::Foreign`] and [`Interp::native_modules`] -- see the `ms-gui`
//! crate, which exposes a wx-style `gui` module backed by egui.

pub mod bc;
pub mod compile;
pub mod error;
pub mod format;
pub mod interp;
pub mod vm;
pub mod intrinsics;
pub mod lexer;
pub mod mt19937;
pub mod parser;
pub mod value;

pub use error::{MsErr, Signal};
pub use interp::Interp;
pub use value::Value;
