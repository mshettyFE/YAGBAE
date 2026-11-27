//! jsmolka's gba-tests (`gba-core/tests/roms/`), run through the real machinery: `Gba::new`,
//! then whole frames. Each ROM runs its tests, leaves 0 or the failing test's number in a result
//! register, waits for VBlank (polling `DISPSTAT`), prints, and spins in a branch-to-self.
//!
//! The first check of the CPU against real hardware rather than the ARM manual. The
//! "unverified" list in `design/cpu_execute.md` is what to suspect first when one fails.

use super::*;

/// Long enough for every test, the VBlank wait and the printing, with plenty to spare.
const FRAMES: u32 = 10;

struct TestRom {
    name: &'static str,
    image: &'static [u8],
    /// Which register the ROM leaves its result in.
    result: usize,
    /// `(first test number, group)`, from the comments in the ROM's top-level `.asm`.
    groups: &'static [(u32, &'static str)],
}

impl TestRom {
    /// The group test number `test` belongs to: the last group starting at or before it.
    /// Groups are listed in order, each running up to where the next one starts.
    fn group_of(&self, test: u32) -> &'static str {
        let mut group = "unknown";
        for &(first, name) in self.groups {
            if first <= test {
                group = name;
            }
        }
        group
    }
}

const ARM: TestRom = TestRom {
    name: "arm.gba",
    image: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/arm.gba")),
    result: 12,
    groups: &[
        (1, "conditions"),
        (50, "branches"),
        (100, "flags"),
        (150, "shifts"),
        (200, "data processing"),
        (250, "PSR transfer"),
        (300, "multiply"),
        (350, "single transfer"),
        (400, "halfword transfer"),
        (450, "swap"),
        (500, "block transfer"),
    ],
};

const THUMB: TestRom = TestRom {
    name: "thumb.gba",
    image: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/thumb.gba")),
    result: 7,
    groups: &[(1, "logical"), (50, "shifts"), (100, "arithmetic"), (150, "branches"), (200, "memory")],
};

/// Run `rom` and panic with the failing test (number and group) unless it passes.
fn run(rom: &TestRom) {
    let mut gba = Gba::new(rom.image.to_vec());
    for _ in 0..FRAMES {
        gba.run_frame();
    }

    // A failure is reported first: printing the number calls a BIOS routine (`swi`), which
    // without a BIOS never returns, but the result register keeps the number.
    let result = gba.cpu_state().registers[rom.result];
    if result != 0 {
        panic!("{}: failed test {result} ({})", rom.name, rom.group_of(result));
    }

    // A pass must have finished: spinning in the final branch-to-self, so PC no longer moves.
    // Otherwise the 0 just means it never got as far as a failing test.
    let pc = gba.cpu_state().registers[15];
    gba.step();
    assert_eq!(gba.cpu_state().registers[15], pc, "{}: not in its final idle loop after {FRAMES} frames (PC {pc:#010x})", rom.name);
}

/// Not under `strict`: tests 234 and 235 deliberately run a compare with Rd = PC, which is
/// unpredictable by the ARM manual (`unpredictable::compare_with_pc_destination`) though the
/// ARM7TDMI's behavior is known, and `strict` panics on every unpredictable case.
#[cfg(not(feature = "strict"))]
#[test]
fn arm_rom_passes() {
    run(&ARM);
}

#[test]
fn thumb_rom_passes() {
    run(&THUMB);
}

