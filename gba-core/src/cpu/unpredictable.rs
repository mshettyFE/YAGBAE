//! Deterministic policies for CPU behavior the ARM7TDMI documentation calls "unpredictable".
//!
//! With the `strict` feature enabled, every case panics instead. That makes emulator bugs
//! which accidentally trigger these paths fail loudly in tests, while normal builds keep
//! running guest code that real hardware would also keep running.

use super::registers::Mode;

/// Panics when built with the `strict` feature; does nothing otherwise.
/// `cfg!` (not `#[cfg]`) keeps the message arguments type-checked and "used" in both builds,
/// so callers don't get unused-variable warnings without `strict`.
macro_rules! strict_violation {
    ($($arg:tt)*) => {
        if cfg!(feature = "strict") {
            panic!($($arg)*);
        }
    };
}

/// Reading the SPSR in User/System mode, which have no SPSR. Returns 0.
pub(super) fn spsr_read_without_spsr(mode: Mode) -> u32 {
    strict_violation!("SPSR read in {mode:?} mode (no SPSR exists; unpredictable on hardware)");
    0
}

/// Writing the SPSR in User/System mode, which have no SPSR. The write is ignored.
pub(super) fn spsr_write_without_spsr(mode: Mode, value: u32) {
    strict_violation!(
        "SPSR write of {value:#010x} in {mode:?} mode (no SPSR exists; unpredictable on hardware)"
    );
}

/// Writing mode bits M[4:0] that are not a valid ARM7TDMI mode (e.g. `0b00000`).
/// Keeps `current` as the mode, so register banking is unchanged. As a consequence, reading
/// the PSR back returns `current`'s mode bits, not the invalid bits that were written.
/// Probably not a problem...
pub(super) fn invalid_mode_bits(psr_bits: u32, current: Mode) -> Mode {
    strict_violation!(
        "invalid mode bits {:#07b} in PSR value {psr_bits:#010x} (unpredictable on hardware)",
        psr_bits & 0b11111
    );
    current
}
