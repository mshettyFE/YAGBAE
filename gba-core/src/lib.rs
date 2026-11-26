//! GBA emulator core: the emulated hardware, with no host (GUI/audio/input) dependencies.

pub const SCREEN_WIDTH: usize = 240;
pub const SCREEN_HEIGHT: usize = 160;

mod hardware;
pub mod bus;
mod scheduler;
