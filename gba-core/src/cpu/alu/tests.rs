//! ALU tests: every operation against a reference computed with 64-bit integers, plus spot
//! checks from the manual.

use super::*;
use AluOp::*;

const OPS: [AluOp; 16] = [And, Eor, Sub, Rsb, Add, Adc, Sbc, Rsc, Tst, Teq, Cmp, Cmn, Orr, Mov, Bic, Mvn];

/// Reference for the arithmetic operations: compute `x + y + carry` exactly in 64 bits, both
/// unsigned (for C) and signed (for V). Subtraction `x - y - borrow` is checked the same way
fn reference_add(x: u32, y: u32, carry: bool) -> (u32, bool, bool) {
    let unsigned = x as u64 + y as u64 + carry as u64;
    let signed = x as i32 as i64 + y as i32 as i64 + carry as i64;
    (unsigned as u32, unsigned > u32::MAX as u64, signed < i32::MIN as i64 || signed > i32::MAX as i64)
}

fn reference_sub(x: u32, y: u32, borrow: bool) -> (u32, bool, bool) {
    let unsigned = x as i64 - y as i64 - borrow as i64;
    let signed = x as i32 as i64 - y as i32 as i64 - borrow as i64;
    // C is "no borrow": set when the exact unsigned difference is not negative.
    (unsigned as u32, unsigned >= 0, signed < i32::MIN as i64 || signed > i32::MAX as i64)
}

fn reference(op: AluOp, a: u32, b: u32, shifter_carry: bool, flags: Flags) -> (u32, Flags) {
    let logical = |value: u32| (value, shifter_carry, flags.v);
    let (value, c, v) = match op {
        And | Tst => logical(a & b),
        Eor | Teq => logical(a ^ b),
        Orr => logical(a | b),
        Mov => logical(b),
        Bic => logical(a & !b),
        Mvn => logical(!b),
        Add | Cmn => reference_add(a, b, false),
        Adc => reference_add(a, b, flags.c),
        Sub | Cmp => reference_sub(a, b, false),
        Sbc => reference_sub(a, b, !flags.c),
        Rsb => reference_sub(b, a, false),
        Rsc => reference_sub(b, a, !flags.c),
    };
    (value, Flags { n: (value as i32) < 0, z: value == 0, c, v })
}

fn interesting() -> Vec<u32> {
    vec![0, 1, 2, 0x7FFF_FFFE, 0x7FFF_FFFF, 0x8000_0000, 0x8000_0001, 0xFFFF_FFFE, 0xFFFF_FFFF]
}

fn all_flags() -> impl Iterator<Item = Flags> {
    (0..16u32).map(|f| Flags { n: f & 8 != 0, z: f & 4 != 0, c: f & 2 != 0, v: f & 1 != 0 })
}

fn check(op: AluOp, a: u32, b: u32, shifter_carry: bool, flags: Flags) {
    assert_eq!(
        alu(op, a, b, shifter_carry, flags),
        reference(op, a, b, shifter_carry, flags),
        "{op:?} a={a:#010x} b={b:#010x} shifter_carry={shifter_carry} flags={flags:?}"
    );
}

/// Every pair of boundary values, every operation, every incoming flag combination.
#[test]
fn boundary_values_match_reference() {
    for op in OPS {
        for a in interesting() {
            for b in interesting() {
                for flags in all_flags() {
                    for shifter_carry in [false, true] {
                        check(op, a, b, shifter_carry, flags);
                    }
                }
            }
        }
    }
}

#[test]
fn random_values_match_reference() {
    let mut x: u32 = 0xA1B2_C3D4;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    };
    for _ in 0..100_000 {
        let (a, b, bits) = (next(), next(), next());
        let flags = Flags { n: bits & 1 != 0, z: bits & 2 != 0, c: bits & 4 != 0, v: bits & 8 != 0 };
        for op in OPS {
            check(op, a, b, bits & 16 != 0, flags);
        }
    }
}

/// Known results from the manual's flag definitions.
#[test]
fn spot_checks() {
    let f = |n, z, c, v| Flags { n, z, c, v };
    let none = Flags::default();
    let cases = [
        // (op, a, b, shifter_carry, flags in, result, flags out, description)
        (Cmp, 5, 5, false, none, 0, f(false, true, true, false), "CMP equal: Z, and C (no borrow)"),
        (Cmp, 0, 1, false, none, 0xFFFF_FFFF, f(true, false, false, false), "0 - 1 borrows: C clear"),
        (Add, 0x7FFF_FFFF, 1, false, none, 0x8000_0000, f(true, false, false, true), "signed overflow"),
        (Add, 0xFFFF_FFFF, 1, false, none, 0, f(false, true, true, false), "unsigned carry out"),
        (Adc, 1, 1, false, f(false, false, true, false), 3, f(false, false, false, false), "ADC adds carry in"),
        (Sbc, 5, 3, false, f(false, false, false, false), 1, f(false, false, true, false), "SBC with C clear subtracts 1"),
        (Rsb, 1, 0, false, none, 0xFFFF_FFFF, f(true, false, false, false), "RSB #0 = negate"),
        (Sub, 0x8000_0000, 1, false, none, 0x7FFF_FFFF, f(false, false, true, true), "MIN - 1 overflows"),
        (Mov, 0, 0, true, f(false, false, false, true), 0, f(false, true, true, true), "MOV: C from shifter, V kept"),
        (Mvn, 0, 0, false, none, 0xFFFF_FFFF, f(true, false, false, false), "MVN #0"),
        (Bic, 0xFF, 0x0F, false, none, 0xF0, f(false, false, false, false), "BIC clears bits"),
        (Tst, 0x10, 0x01, true, none, 0, f(false, true, true, false), "TST no common bits: Z"),
    ];
    for (op, a, b, shifter_carry, flags, result, expected, description) in cases {
        assert_eq!(alu(op, a, b, shifter_carry, flags), (result, expected), "{description}");
    }
}

#[test]
fn only_comparisons_skip_the_result() {
    for op in OPS {
        assert_eq!(op.writes_result(), !matches!(op, Tst | Teq | Cmp | Cmn), "{op:?}");
    }
}
