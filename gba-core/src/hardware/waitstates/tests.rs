//! Access costs per region.

use super::*;
use crate::bus::Access::{NonSeq, Seq};
use crate::bus::Size::{Byte, Half, Word};
use crate::hardware::memory_map::mapping;

/// Cycles for an access at the start of `name`'s range, at the reset wait states.
fn cost(name: &str, size: Size, access: Access) -> u32 {
    let m = mapping(name);
    // Offset by a halfword so ROM accesses don't start a 128 KB block.
    waitstates(m, m.start + 2, size, access, &WaitStates::default())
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
    assert_eq!(waitstates(rom, 0x0802_0000, Half, Seq, &waits), 5, "starts a 128 KB block");
    assert_eq!(waitstates(rom, 0x0802_0002, Half, Seq, &waits), 3, "inside the block");
    // The rule is ROM-only: EWRAM at the same offset is unaffected.
    assert_eq!(waitstates(mapping("EWRAM"), 0x0202_0000, Half, Seq, &waits), 3);
}
