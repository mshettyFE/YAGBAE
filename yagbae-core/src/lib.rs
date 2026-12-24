//! GBA emulator core: the emulated hardware, with no host (GUI/audio/input) dependencies.

pub const SCREEN_WIDTH: usize = 240;
pub const SCREEN_HEIGHT: usize = 160;

/// The built-in BIOS: the [Cult-of-GBA BIOS](https://github.com/Cult-of-GBA/BIOS) (MIT), an
/// open-source replacement with no Nintendo code. What `Gba::with_bios` / `Gba::boot` take when
/// the host has no BIOS image.
pub const BUILT_IN_BIOS: &[u8] = include_bytes!("../assets/cult-of-gba-bios.bin");

/// `BUILT_IN_BIOS`'s licence (MIT). A frontend shows it (`--licenses`).
pub const BUILT_IN_BIOS_LICENSE: &str = include_str!("../assets/LICENSE-cult-of-gba-bios");

/// Panics when built with the `strict` feature; does nothing otherwise. For the cases real
/// hardware leaves unpredictable or undocumented: the CPU's (`cpu/unpredictable.rs`) and the
/// rest of the hardware's (`hardware/unpredictable.rs`). Defined here, before the modules, so
/// it's in scope in all of them.
/// `cfg!` (not `#[cfg]`) keeps the message arguments type-checked and "used" in both builds,
/// so callers don't get unused-variable warnings without `strict`.
macro_rules! strict_violation {
    ($($arg:tt)*) => {
        if cfg!(feature = "strict") {
            panic!($($arg)*);
        }
    };
}

pub mod audio;
mod bits;
mod bitset;
mod bus;
mod cpu;
mod field;
mod gba;
mod hardware;
mod input_log;
pub mod profile;
pub mod replay;
mod save;
pub mod state;
pub mod trace;
pub mod watch;

pub use cpu::disassemble;
pub use gba::{Gba, MachineState, Stop};
pub use hardware::cartridge::{BackupType, Cartridge, DateTime, MAX_ROM_SIZE, RtcSettings};
pub use hardware::ppu::Frame;
pub use input_log::{InputChange, InputLog, InputLogError};
pub use replay::{Header, Replay, ReplayError};
pub use save::{StateError, Thumbnail, crc32};
#[cfg(any(test, feature = "test-rng"))]
pub mod test_rng;
