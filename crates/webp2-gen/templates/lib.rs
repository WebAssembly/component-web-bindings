//! Rust bindings for the web, designed for the WebAssembly Component Model's
//! Web Preview 2.

#[allow(dead_code)]
mod bindings;
mod extras;

pub use bindings::wasm::js::*;
pub use extras::*;
