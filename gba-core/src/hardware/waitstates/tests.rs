//! Access costs per region, every `WAITCNT` field, the 128 KB ROM rule, and the register's
//! read/write behavior.

use super::*;
use crate::hardware::io::ByteMask;
use crate::bus::Access::{NonSeq, Seq};
use crate::bus::Size::{Byte, Half, Word};
use crate::hardware::memory_map::mapping;

/// Wait states with `WAITCNT` = `register`.
fn with(register: u16) -> WaitStates {
    let mut waits = WaitStates::default();
    waits.write(register, ByteMask::Both);
    waits
}

/// Cycles for a halfword access just inside `name`'s range (offset so ROM accesses don't start
/// a 128 KB block).
fn half(waits: &WaitStates, name: &str, access: Access) -> u32 {
    let m = mapping(name);
    waits.cost(m, m.start + 2, Half, access)
}

/// Cycles for an access just inside `name`'s range, at the reset `WAITCNT`.
fn cost(name: &str, size: Size, access: Access) -> u32 {
    let m = mapping(name);
    WaitStates::default().cost(m, m.start + 2, size, access)
}

#[test]
fn reset_costs_per_region() {
    // (region, [byte, halfword, word] cycles, non-sequential)
    let cases = [
        ("BIOS", [1, 1, 1]),
        ("IWRAM", [1, 1, 1]),
        ("IO", [1, 1, 1]),
        ("OAM", [1, 1, 1]),
        ("Palette", [1, 1, 2]), // halfword bus: a word is two accesses
        ("VRAM", [1, 1, 2]),
        ("EWRAM", [3, 3, 6]),   // 2 wait states per access
        ("Save", [5, 5, 5]),    // byte bus, 4 wait states at reset; a word is still one access
    ];
    for (name, [byte, half, word]) in cases {
        assert_eq!([cost(name, Byte, NonSeq), cost(name, Half, NonSeq), cost(name, Word, NonSeq)], [byte, half, word], "{name}");
    }
}

/// At reset every ROM window costs 5 cycles non-sequential; sequential is 3, 5 and 9.
/// A word is a halfword access of the requested type followed by a sequential one.
#[test]
fn reset_rom_costs() {
    // (window, halfword N, halfword S, word N, word S)
    let cases = [
        ("ROM (wait state 0)", 5, 3, 5 + 3, 3 + 3),
        ("ROM (wait state 1)", 5, 5, 5 + 5, 5 + 5),
        ("ROM (wait state 2)", 5, 9, 5 + 9, 9 + 9),
    ];
    for (name, half_n, half_s, word_n, word_s) in cases {
        assert_eq!(
            [cost(name, Half, NonSeq), cost(name, Half, Seq), cost(name, Word, NonSeq), cost(name, Word, Seq)],
            [half_n, half_s, word_n, word_s],
            "{name}"
        );
    }
}

/// A sequential ROM access that starts a new 128 KB block is charged as non-sequential.
#[test]
fn sequential_rom_access_at_a_128k_boundary_is_non_sequential() {
    let rom = mapping("ROM (wait state 0)");
    let waits = WaitStates::default();
    assert_eq!(waits.cost(rom, 0x0802_0000, Half, Seq), 5, "starts a 128 KB block");
    assert_eq!(waits.cost(rom, 0x0802_0002, Half, Seq), 3, "inside the block");
    // The rule is ROM-only: EWRAM at the same offset is unaffected.
    assert_eq!(waits.cost(mapping("EWRAM"), 0x0202_0000, Half, Seq), 3);
}

#[test]
fn save_field() {
    let save: Vec<u32> = (0..4).map(|v| half(&with(v), "Save", NonSeq) - 1).collect();
    assert_eq!(save, [4, 3, 2, 8]);
}

#[test]
fn rom_non_sequential_fields() {
    // (window, field's low bit)
    for (name, lo) in [("ROM (wait state 0)", 2), ("ROM (wait state 1)", 5), ("ROM (wait state 2)", 8)] {
        let waits: Vec<u32> = (0..4).map(|v| half(&with(v << lo), name, NonSeq) - 1).collect();
        assert_eq!(waits, [4, 3, 2, 8], "{name}");
    }
}

#[test]
fn rom_sequential_bits() {
    // (window, bit, wait states when the bit is 0)
    for (name, bit, slow) in [("ROM (wait state 0)", 4, 2), ("ROM (wait state 1)", 7, 4), ("ROM (wait state 2)", 10, 8)] {
        let seq = |register| half(&with(register), name, Seq) - 1;
        assert_eq!([seq(0), seq(1 << bit)], [slow, 1], "{name}");
    }
}

/// Each field changes only its own wait states.
#[test]
fn fields_are_independent() {
    let changed = with(0b11 << 5); // window 1 non-sequential = 8
    let reset = WaitStates::default();
    for name in ["ROM (wait state 0)", "ROM (wait state 1)", "ROM (wait state 2)", "Save"] {
        for access in [NonSeq, Seq] {
            let expected = if (name, access) == ("ROM (wait state 1)", NonSeq) { 1 + 8 } else { half(&reset, name, access) };
            assert_eq!(half(&changed, name, access), expected, "{name} {access:?}");
        }
    }
}

/// The setting most commercial games write: ROM window 0 at "3/1" (4-cycle non-sequential,
/// 2-cycle sequential halfword accesses), save memory at 8 wait states.
#[test]
fn common_game_setting() {
    let waits = with(0x4317);
    let rom = mapping("ROM (wait state 0)");
    assert_eq!(waits.cost(rom, 0x0800_0002, Half, NonSeq), 4);
    assert_eq!(waits.cost(rom, 0x0800_0002, Half, Seq), 2);
    assert_eq!(waits.cost(rom, 0x0800_0004, Word, NonSeq), 4 + 2);
    assert_eq!(waits.cost(mapping("Save"), 0x0E00_0000, Byte, NonSeq), 1 + 8);
}

/// Bits that don't affect timing (PHI output, prefetch enable) still read back as written.
#[test]
fn reads_back_what_was_written() {
    assert_eq!(with(0x5817).read(), 0x5817);
}

#[test]
fn bit_15_is_read_only() {
    assert_eq!(with(0xFFFF).read(), 0x7FFF);
}

#[test]
fn byte_writes_merge() {
    let mut waits = with(0x0400); // window 2 sequential fast
    waits.write(0x0003, ByteMask::Low); // save memory = 8, high byte untouched
    assert_eq!(waits.read(), 0x0403);
    assert_eq!([half(&waits, "Save", NonSeq), half(&waits, "ROM (wait state 2)", Seq)], [1 + 8, 1 + 1]);
    waits.write(0x0000, ByteMask::High);
    assert_eq!(waits.read(), 0x0003);
    assert_eq!(half(&waits, "ROM (wait state 2)", Seq), 1 + 8);
}

/// The snapshot decodes every field: at reset, and at the common "3/1" setting with prefetch.
#[test]
fn state_snapshot() {
    use crate::state::RomWaits;
    let waits = |non_sequential, sequential| RomWaits { non_sequential, sequential };
    let reset = WaitStates::default().state();
    assert_eq!((reset.waitcnt, reset.rom, reset.save, reset.prefetch), (0, [waits(4, 2), waits(4, 4), waits(4, 8)], 4, false));
    let s = with(0x4317).state();
    assert_eq!((s.waitcnt, s.rom, s.save, s.prefetch), (0x4317, [waits(3, 1), waits(4, 4), waits(8, 8)], 8, true));
}
