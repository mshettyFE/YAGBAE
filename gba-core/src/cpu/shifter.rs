//! The barrel shifter: shifts an operand and produces the shifter carry-out.
//!
//! - `shift_by_immediate`: `Rm, <shift> #n` with a 5-bit amount. Amount 0 is special:
//!   LSL #0 leaves value and carry alone, LSR #0 / ASR #0 mean a shift by 32, ROR #0 means RRX.
//! - `shift_by_register`: `Rm, <shift> Rs`, amount = bottom byte of Rs (0–255). Amount 0
//!   leaves value and carry alone; amounts >= 32 saturate (see `shift_nonzero`).
//! - `rotated_immediate`: `#imm8` rotated right by `2 * rotate`.

use super::instruction::{RotatedImmediate, ShiftType};

/// A shifted value and the shifter carry-out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shifted {
    pub value: u32,
    pub carry: bool,
}

/// `Rm, <shift> #amount` (amount 0–31 as encoded).
pub fn shift_by_immediate(shift: ShiftType, value: u32, amount: u8, carry_in: bool) -> Shifted {
    debug_assert!(amount < 32);
    match (shift, amount) {
        (ShiftType::Lsl, 0) => Shifted { value, carry: carry_in },
        (ShiftType::Lsr | ShiftType::Asr, 0) => shift_nonzero(shift, value, 32),
        (ShiftType::Ror, 0) => {
            // RRX: rotate right by one through the carry flag.
            Shifted { value: ((carry_in as u32) << 31) | (value >> 1), carry: value & 1 != 0 }
        }
        _ => shift_nonzero(shift, value, amount as u32),
    }
}

/// `Rm, <shift> Rs`, where `amount` is the bottom byte of Rs.
pub fn shift_by_register(shift: ShiftType, value: u32, amount: u8, carry_in: bool) -> Shifted {
    if amount == 0 {
        Shifted { value, carry: carry_in }
    } else {
        shift_nonzero(shift, value, amount as u32)
    }
}

/// `#imm`: the 8-bit value rotated right by `2 * rotate`. Rotation 0 leaves the carry alone;
/// otherwise the carry-out is bit 31 of the result.
pub fn rotated_immediate(imm: RotatedImmediate, carry_in: bool) -> Shifted {
    let value = (imm.value as u32).rotate_right(2 * imm.rotate as u32);
    let carry = if imm.rotate == 0 { carry_in } else { value >> 31 != 0 };
    Shifted { value, carry }
}

/// A shift by 1–255, with the hardware's behavior at and beyond 32:
///
/// | shift | amount 32            | amount > 32          |
/// |-------|----------------------|----------------------|
/// | LSL   | 0, carry = bit 0     | 0, carry = 0         |
/// | LSR   | 0, carry = bit 31    | 0, carry = 0         |
/// | ASR   | all bit 31, carry = bit 31 (same for every amount >= 32) |
/// | ROR   | rotate by `amount % 32`; a multiple of 32 leaves the value, carry = bit 31 |
fn shift_nonzero(shift: ShiftType, value: u32, amount: u32) -> Shifted {
    debug_assert!((1..=255).contains(&amount));
    let bit = |n: u32| (value >> n) & 1 != 0;
    let (value, carry) = match shift {
        ShiftType::Lsl => match amount {
            1..=31 => (value << amount, bit(32 - amount)),
            32 => (0, bit(0)),
            _ => (0, false),
        },
        ShiftType::Lsr => match amount {
            1..=31 => (value >> amount, bit(amount - 1)),
            32 => (0, bit(31)),
            _ => (0, false),
        },
        ShiftType::Asr => match amount {
            1..=31 => (((value as i32) >> amount) as u32, bit(amount - 1)),
            _ => (((value as i32) >> 31) as u32, bit(31)),
        },
        ShiftType::Ror => match amount % 32 {
            0 => (value, bit(31)),
            r => (value.rotate_right(r), bit(r - 1)),
        },
    };
    Shifted { value, carry }
}

#[cfg(test)]
mod tests;
