//! The GBA frontend, as a library: the `Emulator` app and its pieces. The native binary
//! (`native`) and the browser entry (`web`, wasm) each supply what their platform needs and run
//! the same app.

pub mod app;
pub mod audio;
pub mod config;
pub mod games;
pub mod keys;
pub mod rtc;
pub mod session;
pub mod store;
pub mod touch;

/// The native entry: the command line, `std::fs` for the ROM and BIOS, `cpal` audio, and
/// `eframe::run_native`.
#[cfg(not(target_arch = "wasm32"))]
pub mod native;

/// The browser entry: `eframe::WebRunner` over a canvas, started from JavaScript.
#[cfg(target_arch = "wasm32")]
pub mod web;
