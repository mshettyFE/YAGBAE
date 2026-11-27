//! GBA emulator core: the emulated hardware, with no host (GUI/audio/input) dependencies.

pub const SCREEN_WIDTH: usize = 240;
pub const SCREEN_HEIGHT: usize = 160;

pub mod bus;
mod hardware;
mod cpu;
#[cfg(test)]
mod test_rng;
