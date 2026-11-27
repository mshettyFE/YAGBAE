//! Barrel shifter tests: a few spot checks from the ARM manual, then every shift type and
//! amount against a naive reference.

use super::*;
use ShiftType::*;

// ---------------------------------------------------------------------------------------------
// Reference: shift one bit at a time. The carry is whatever bit fell off last.
// ---------------------------------------------------------------------------------------------

/// Shift by `amount` single-bit steps; with 0 steps the carry is unchanged.
fn reference(shift: ShiftType, mut value: u32, amount: u32, mut carry: bool) -> Shifted {
    for _ in 0..amount {
        match shift {
            Lsl => {
                carry = value & 0x8000_0000 != 0;
                value <<= 1;
            }
            Lsr => {
                carry = value & 1 != 0;
                value >>= 1;
            }
            Asr => {
                carry = value & 1 != 0;
                value = (value >> 1) | (value & 0x8000_0000);
            }
            Ror => {
                carry = value & 1 != 0;
                value = (value >> 1) | ((carry as u32) << 31);
            }
        }
    }
    Shifted { value, carry }
}

/// The manual's table for the immediate forms, translated into the reference.
fn reference_immediate(shift: ShiftType, value: u32, amount: u8, carry: bool) -> Shifted {
    match (shift, amount) {
        (Lsr | Asr, 0) => reference(shift, value, 32, carry), // LSR #0 / ASR #0 mean #32
        (Ror, 0) => {
            // RRX: one step of a 33-bit rotate through the carry.
            Shifted { value: ((carry as u32) << 31) | (value >> 1), carry: value & 1 != 0 }
        }
        _ => reference(shift, value, amount as u32, carry),
    }
}

/// Interesting values plus pseudo-random ones.
fn test_values() -> Vec<u32> {
    let mut values = vec![0, 1, 2, 0x7FFF_FFFF, 0x8000_0000, 0x8000_0001, 0xFFFF_FFFF, 0xAAAA_AAAA, 0x5555_5555];
    let mut x: u32 = 0xC0FF_EE11;
    for _ in 0..64 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        values.push(x);
    }
    values
}

const SHIFTS: [ShiftType; 4] = [Lsl, Lsr, Asr, Ror];

#[test]
fn register_shifts_match_reference() {
    for value in test_values() {
        for shift in SHIFTS {
            for amount in 0..=255u8 {
                for carry in [false, true] {
                    assert_eq!(
                        shift_by_register(shift, value, amount, carry),
                        reference(shift, value, amount as u32, carry),
                        "{value:#010x}, {shift:?} by register {amount}, carry in {carry}"
                    );
                }
            }
        }
    }
}

#[test]
fn immediate_shifts_match_reference() {
    for value in test_values() {
        for shift in SHIFTS {
            for amount in 0..32u8 {
                for carry in [false, true] {
                    assert_eq!(
                        shift_by_immediate(shift, value, amount, carry),
                        reference_immediate(shift, value, amount, carry),
                        "{value:#010x}, {shift:?} #{amount}, carry in {carry}"
                    );
                }
            }
        }
    }
}

/// Every one of the 4096 encodable immediates: the value is `imm8` rotated right by
/// `2 * rotate`, and the carry is bit 31 of the result unless the rotation is 0.
#[test]
fn rotated_immediates_match_reference() {
    for value in 0..=255u8 {
        for rotate in 0..16u8 {
            for carry in [false, true] {
                let expected = reference(Ror, value as u32, 2 * rotate as u32, carry);
                assert_eq!(
                    rotated_immediate(RotatedImmediate { value, rotate }, carry),
                    expected,
                    "#{value:#x} ror {}, carry in {carry}",
                    2 * rotate
                );
            }
        }
    }
}

/// A few cases straight from the manual's descriptions.
#[test]
fn spot_checks_from_the_manual() {
    let s = |value, carry| Shifted { value, carry };
    let cases = [
        // (result, expected, description)
        (shift_by_immediate(Lsl, 0x8000_0001, 1, false), s(0x0000_0002, true), "LSL #1: carry = old bit 31"),
        (shift_by_immediate(Lsl, 0x1234_5678, 0, true), s(0x1234_5678, true), "LSL #0: value and carry unchanged"),
        (shift_by_immediate(Lsr, 0x8000_0000, 0, false), s(0, true), "LSR #0 = LSR #32: 0, carry = bit 31"),
        (shift_by_immediate(Asr, 0x8000_0000, 0, false), s(0xFFFF_FFFF, true), "ASR #0 = ASR #32: all sign bits"),
        (shift_by_immediate(Ror, 0x0000_0001, 0, true), s(0x8000_0000, true), "ROR #0 = RRX: carry in to bit 31"),
        (shift_by_register(Lsl, 0x0000_0001, 32, false), s(0, true), "LSL by 32: 0, carry = bit 0"),
        (shift_by_register(Lsl, 0xFFFF_FFFF, 33, true), s(0, false), "LSL by 33: 0, carry 0"),
        (shift_by_register(Lsr, 0x8000_0000, 32, false), s(0, true), "LSR by 32: 0, carry = bit 31"),
        (shift_by_register(Asr, 0x4000_0000, 200, true), s(0, false), "ASR by >= 32: sign fill, carry = bit 31"),
        (shift_by_register(Ror, 0x8000_0001, 32, false), s(0x8000_0001, true), "ROR by 32: unchanged, carry = bit 31"),
        (shift_by_register(Ror, 0x0000_0002, 33, false), s(0x0000_0001, false), "ROR by 33 = ROR by 1"),
        (shift_by_register(Lsr, 0xFFFF_FFFF, 0, true), s(0xFFFF_FFFF, true), "register amount 0: unchanged"),
        (rotated_immediate(RotatedImmediate { value: 0xFF, rotate: 4 }, false), s(0xFF00_0000, true), "#0xFF000000"),
        (rotated_immediate(RotatedImmediate { value: 0x01, rotate: 0 }, true), s(1, true), "rotation 0 keeps carry"),
    ];
    for (got, expected, description) in cases {
        assert_eq!(got, expected, "{description}");
    }
}
