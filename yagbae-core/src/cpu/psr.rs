//! Program Status Register (CPSR/SPSR) in decoded form.
//! Can be constructed on the fly
//!
//! Bit layout:
//! ```text
//! 31 30 29 28 | 27 ........ 8 | 7 6 5 | 4 ... 0
//!  N  Z  C  V |   reserved    | I F T | M[4:0]
//! ```

use std::fmt;

use super::registers::Mode;
use crate::field::Field;
use super::unpredictable;

const N: Field = Field::bit(31);
const Z: Field = Field::bit(30);
const C: Field = Field::bit(29);
const V: Field = Field::bit(28);
/// IRQs disabled.
pub(super) const I: Field = Field::bit(7);
/// FIQs disabled.
pub(super) const F: Field = Field::bit(6);
/// THUMB state.
pub(super) const T: Field = Field::bit(5);
const MODE: Field = Field::new(0, 5);
/// Bits 8–27: no meaning on the ARM7TDMI.
const RESERVED_MASK: u32 = !(N.mask() | Z.mask() | C.mask() | V.mask() | I.mask() | F.mask() | T.mask() | MODE.mask());

/// The condition flags, bits 31–28 of a PSR. Set by the ALU, read by condition checks.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Flags {
    /// Negative: result bit 31 was set.
    pub n: bool,
    /// Zero: result was zero.
    pub z: bool,
    /// Carry: unsigned overflow, or the barrel shifter's carry-out.
    pub c: bool,
    /// Overflow: signed overflow.
    pub v: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Psr {
    /// N, Z, C, V.
    pub flags: Flags,
    /// I: IRQs are masked.
    pub irq_disabled: bool,
    /// F: FIQs are masked.
    pub fiq_disabled: bool,
    /// T: executing THUMB (16-bit) code instead of ARM (32-bit).
    pub thumb: bool,
    pub mode: Mode,
    /// Bits 8–27, kept exactly as written so that `MSR` then `MRS` round-trips.
    reserved: u32,
}

impl Psr {
    /// Decode a raw PSR value, e.g. from `MSR`. Invalid mode bits are unpredictable; the mode
    /// then falls back to `current_mode` (see `unpredictable::invalid_mode_bits`).
    pub fn from_bits(bits: u32, current_mode: Mode) -> Psr {
        let mode = match Mode::from_bits(MODE.get(bits)) {
            Some(mode) => mode,
            None => unpredictable::invalid_mode_bits(bits, current_mode),
        };
        Psr::with_mode(bits, mode)
    }

    /// Decode a raw PSR value, or `None` if its mode bits aren't a valid mode. For looking at a
    /// value (snapshots), where garbage in an SPSR is legitimate rather than an unpredictable
    /// case.
    pub fn try_from_bits(bits: u32) -> Option<Psr> {
        Mode::from_bits(MODE.get(bits)).map(|mode| Psr::with_mode(bits, mode))
    }

    /// Every field from `bits`, except the mode, which the caller has already decided.
    fn with_mode(bits: u32, mode: Mode) -> Psr {
        Psr {
            flags: Flags {
                n: N.flag(bits),
                z: Z.flag(bits),
                c: C.flag(bits),
                v: V.flag(bits),
            },
            irq_disabled: I.flag(bits),
            fiq_disabled: F.flag(bits),
            thumb: T.flag(bits),
            mode,
            reserved: bits & RESERVED_MASK,
        }
    }

    /// Encode as a raw PSR value, e.g. for `MRS`.
    pub fn to_bits(self) -> u32 {
        N.put_flag(self.flags.n)
            | Z.put_flag(self.flags.z)
            | C.put_flag(self.flags.c)
            | V.put_flag(self.flags.v)
            | I.put_flag(self.irq_disabled)
            | F.put_flag(self.fiq_disabled)
            | T.put_flag(self.thumb)
            | self.mode.bits()
            | self.reserved
    }
}

/// Compact, as debuggers show it: each bit's letter in uppercase when set, lowercase when clear
/// (`NZCV` flags, then `IFT`: IRQs masked, FIQs masked, THUMB), then the mode. E.g.
/// `nZCv Ift sys`: Z and C set, IRQs masked, FIQs enabled, ARM state, System mode.
impl fmt::Display for Psr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let letter = |set: bool, upper: char| if set { upper } else { upper.to_ascii_lowercase() };
        let Flags { n, z, c, v } = self.flags;
        write!(
            f,
            "{}{}{}{} {}{}{} {}",
            letter(n, 'N'),
            letter(z, 'Z'),
            letter(c, 'C'),
            letter(v, 'V'),
            letter(self.irq_disabled, 'I'),
            letter(self.fiq_disabled, 'F'),
            letter(self.thumb, 'T'),
            self.mode.abbreviation()
        )
    }
}

#[cfg(test)]
mod tests;
