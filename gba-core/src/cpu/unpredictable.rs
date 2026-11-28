//! Deterministic policies for CPU behavior the ARM7TDMI documentation calls "unpredictable".
//!
//! With the `strict` feature enabled, every case panics instead. That makes emulator bugs
//! which accidentally trigger these paths fail loudly in tests, while normal builds keep
//! running guest code that real hardware would also keep running.

use super::instruction::HalfwordKind;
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

/// A halfword-transfer store with a signed kind (L = 0, SH = 10/11). Not defined on ARMv4T
/// (on ARMv5 these encodings became LDRD/STRD). Does nothing.
pub(super) fn signed_halfword_store(kind: HalfwordKind) {
    strict_violation!("store with signed halfword kind {kind:?} (not defined on ARMv4T)");
}

/// A load/store writing back to PC as the base register. The writeback is skipped.
pub(super) fn writeback_to_pc() {
    strict_violation!("load/store writeback with Rn = PC (unpredictable on hardware)");
}

/// MSR trying to change the CPSR's T bit. The ARM manual says the T bit must only change
/// through BX (or exception entry/return); the write to T is ignored.
pub(super) fn msr_changes_thumb_bit() {
    strict_violation!("MSR changing the CPSR T bit (unpredictable on hardware)");
}

/// A compare (TST/TEQ/CMP/CMN) with S and Rd = PC. Rd should be zero for compares on ARMv4,
/// but the ARM7TDMI still does what older ARMs' TEQP did: CPSR = SPSR (mode, flags, and T),
/// with no pipeline refill (verified by gba-tests ARM 234 and 235). If T changes, execution
/// continues in the new state from a PC computed in the old one: incoherent, as on hardware.
pub(super) fn compare_with_pc_destination() {
    strict_violation!("compare with Rd = PC (unpredictable on ARMv4)");
}

/// An ARM instruction with condition NV (0b1111): reserved on ARMv4 (ARMv5 later reused the
/// space for unconditional instructions). Treated as "never": the instruction does nothing, as
/// the condition's name suggests (`Flags::satisfies` evaluates NV as false).
pub(super) fn nv_condition(opcode: u32) {
    strict_violation!("ARM opcode {opcode:#010x} with condition NV (reserved on ARMv4; unpredictable)");
}

/// A multiply, SWP or MRS with PC as a destination register. The value is written to PC and
/// the write treated as a branch (the pipeline is refilled), so the CPU stays consistent.
pub(super) fn pc_as_destination() {
    strict_violation!("multiply/SWP/MRS with PC as a destination (unpredictable on hardware)");
}
