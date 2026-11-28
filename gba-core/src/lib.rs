//! GBA emulator core: the emulated hardware, with no host (GUI/audio/input) dependencies.

pub const SCREEN_WIDTH: usize = 240;
pub const SCREEN_HEIGHT: usize = 160;

mod bits;
mod bus;
mod field;
mod cpu;
mod gba;
mod hardware;
pub mod profile;
pub mod state;
pub mod trace;
pub mod watch;

pub use gba::{Gba, Stop};
#[cfg(test)]
mod test_rng;
