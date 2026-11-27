//! Multiply execution: results against 128-bit arithmetic, flags, register order, and the
//! early-termination cycle counts.

use super::multiplier_cycles;
use crate::bus::test_bus::Transaction;
use crate::cpu::registers::Reg::*;
use crate::cpu::test_asm::*;
use crate::cpu::test_harness::run_arm;
use crate::cpu::CPU;

fn xorshift(x: &mut u32) -> u32 {
    *x ^= *x << 13;
    *x ^= *x >> 17;
    *x ^= *x << 5;
    *x
}

// ---------------------------------------------------------------------------------------------
// Cycle counts
// ---------------------------------------------------------------------------------------------

/// Reference: the smallest m in 1..=4 such that Rs shifted right by 8m (arithmetically for
/// signed) leaves nothing but copies of the stop value.
fn reference_cycles(rs: u32, signed: bool) -> u32 {
    (1..4)
        .find(|&m| {
            let rest = if signed { ((rs as i32) >> (8 * m)) as u32 } else { rs >> (8 * m) };
            rest == 0 || (signed && rest == u32::MAX)
        })
        .unwrap_or(4)
}

/// Values where the early-termination answer changes: for every bit position, the patterns
/// that put a run of zeros or ones right up against that bit.
fn boundary_patterns() -> Vec<u32> {
    let mut values = Vec::new();
    for bit in 0..32 {
        let single = 1u32 << bit;
        let below = single - 1;
        values.push(single); // one set bit:        0...010...0
        values.push(below); // all bits below:      0...001...1
        values.push(!single); // all but one bit:   1...101...1
        values.push(!below); // this bit and above: 1...110...0
    }
    values
}

/// `count` deterministic pseudo-random values (same sequence every run).
fn random_values(count: usize) -> Vec<u32> {
    let mut x = 0x1357_9BDF;
    (0..count).map(|_| xorshift(&mut x)).collect()
}

#[test]
fn multiplier_cycles_match_reference() {
    let values = boundary_patterns().into_iter().chain(random_values(10_000));
    for rs in values {
        for signed in [false, true] {
            assert_eq!(multiplier_cycles(rs, signed), reference_cycles(rs, signed), "Rs = {rs:#010x}, signed = {signed}");
        }
    }
}

#[test]
fn multiplier_cycles_spot_checks() {
    let cases = [
        (0x0000_00FF, true, 1),
        (0x0000_0100, true, 2),
        (0x00FF_FFFF, true, 3),
        (0x0100_0000, true, 4),
        (0xFFFF_FFFF, true, 1),  // all ones: early stop for signed
        (0xFFFF_FFFF, false, 4), // but not for unsigned
        (0xFFFF_8000, true, 2),
    ];
    for (rs, signed, m) in cases {
        assert_eq!(multiplier_cycles(rs, signed), m, "Rs = {rs:#010x}, signed = {signed}");
    }
}

// ---------------------------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------------------------

/// Run one multiply with R1 = a (Rm), R2 = b (Rs), R3/R4 = accumulator (or Rn = R3).
fn run_multiply(program: u32, a: u32, b: u32, acc_lo: u32, acc_hi: u32) -> CPU {
    run_arm(&[program], 1, |cpu| {
        cpu.write_reg(R1, a);
        cpu.write_reg(R2, b);
        cpu.write_reg(R3, acc_lo);
        cpu.write_reg(R4, acc_hi);
    })
    .0
}

#[test]
fn results_match_128_bit_arithmetic() {
    let mut x = 0x2468_ACE0;
    let edges = [0, 1, 2, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF];
    let mut inputs: Vec<(u32, u32)> = edges.iter().flat_map(|&a| edges.iter().map(move |&b| (a, b))).collect();
    inputs.extend((0..300).map(|_| (xorshift(&mut x), xorshift(&mut x))));

    for (a, b) in inputs {
        let (lo, hi) = (xorshift(&mut x), xorshift(&mut x));
        let acc = ((hi as u128) << 32) | lo as u128;
        let signed = |v: u32| v as i32 as i128;
        let split = |v: u128| (v as u32, (v >> 32) as u32);

        let cpu = run_multiply(mul(R0, R1, R2), a, b, lo, hi);
        assert_eq!(cpu.read_reg(R0), ((a as u128 * b as u128) as u32), "MUL {a:#x} * {b:#x}");

        let cpu = run_multiply(mla(R0, R1, R2, R3), a, b, lo, hi);
        assert_eq!(cpu.read_reg(R0), ((a as u128 * b as u128 + lo as u128) as u32), "MLA");

        let cpu = run_multiply(umull(R5, R6, R1, R2), a, b, lo, hi);
        assert_eq!((cpu.read_reg(R5), cpu.read_reg(R6)), split(a as u128 * b as u128), "UMULL {a:#x} * {b:#x}");

        let cpu = run_multiply(smull(R5, R6, R1, R2), a, b, lo, hi);
        assert_eq!((cpu.read_reg(R5), cpu.read_reg(R6)), split((signed(a) * signed(b)) as u128), "SMULL {a:#x} * {b:#x}");

        let cpu = run_multiply(umlal(R3, R4, R1, R2), a, b, lo, hi);
        assert_eq!((cpu.read_reg(R3), cpu.read_reg(R4)), split(a as u128 * b as u128 + acc), "UMLAL");

        let cpu = run_multiply(smlal(R3, R4, R1, R2), a, b, lo, hi);
        let expected = (signed(a) * signed(b)).wrapping_add(acc as i64 as i128) as u128;
        assert_eq!((cpu.read_reg(R3), cpu.read_reg(R4)), split(expected), "SMLAL");
    }
}

// ---------------------------------------------------------------------------------------------
// Flags and timing
// ---------------------------------------------------------------------------------------------

#[test]
fn s_sets_n_and_z_and_leaves_c_and_v() {
    let run_flags = |program, a, b| {
        run_arm(&[program], 1, |cpu| {
            let mut psr = cpu.status_register();
            psr.flags.c = true;
            psr.flags.v = true;
            cpu.set_status_register(psr);
            cpu.write_reg(R1, a);
            cpu.write_reg(R2, b);
        })
        .0
        .status_register()
        .flags
    };
    let f = run_flags(with_s(mul(R0, R1, R2)), 0, 5);
    assert!(f.z && !f.n && f.c && f.v, "MULS zero result: {f:?}");
    let f = run_flags(with_s(mul(R0, R1, R2)), 0xFFFF_FFFF, 1);
    assert!(!f.z && f.n, "MULS negative 32-bit result: {f:?}");
    let f = run_flags(with_s(umull(R5, R6, R1, R2)), 0x8000_0000, 2);
    assert!(!f.z && !f.n, "UMULL 0x1_0000_0000: N from bit 63, Z over 64 bits: {f:?}");
    let f = run_flags(with_s(smull(R5, R6, R1, R2)), 0xFFFF_FFFF, 1);
    assert!(f.n && !f.z, "SMULL -1: N from bit 63: {f:?}");
    let f = run_flags(mul(R0, R1, R2), 0, 5);
    assert!(!f.z, "no S: flags untouched");
}

/// Internal cycles: MUL m, MLA m + 1, MULL m + 1, MLAL m + 2 (Rs = 0x100 gives m = 2).
#[test]
fn internal_cycles() {
    let cases = [
        (mul(R0, R1, R2), 2),
        (mla(R0, R1, R2, R3), 3),
        (umull(R5, R6, R1, R2), 3),
        (smlal(R3, R4, R1, R2), 4),
    ];
    for (program, cycles) in cases {
        let (_, bus) = run_arm(&[program], 1, |cpu| cpu.write_reg(R2, 0x100));
        let internal: Vec<_> = bus.transactions.iter().filter(|t| matches!(t, Transaction::Internal { .. })).collect();
        assert_eq!(internal, [&Transaction::Internal { cycles }], "{program:#010x}");
    }
}
