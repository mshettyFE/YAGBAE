//! jsmolka's gba-tests (`yagbae-core/tests/roms/`), run through the real machinery: `Gba::new`,
//! then whole frames. Each ROM runs its tests, leaves 0 or the failing test's number in a result
//! register, waits for VBlank (polling `DISPSTAT`), prints, and spins in a branch-to-self.
//!
//! The first check of the CPU against real hardware rather than the ARM manual. The
//! "unverified" list in `design/cpu_execute.md` is what to suspect first when one fails.
//!
//! On failure the message carries the timeline's last entries (CPU steps, IO accesses, events),
//! so the path to the failure is in the test output.

use super::*;
use crate::trace::TimelineCapacity;

/// Long enough for every test, the VBlank wait and the printing, with plenty to spare: most ROMs.
const FRAMES: u32 = 10;
/// The Flash ROMs fill the whole chip a byte at a time, a command before each, at 8 wait states
/// an access (tests 10 and 11): between 40 and 80 frames.
const FLASH_FRAMES: u32 = 120;

/// What a failure dump shows: the last stretch of code, and the device activity around it.
const DUMP: TimelineCapacity = TimelineCapacity { events: 16, io: 32, steps: 48, dma: 16, input: 1, backup: 32 };

/// Where an SWI and an IRQ jump: into the BIOS, which isn't there. A failing ROM prints its
/// result through a BIOS call, so the harness stops at these, before running into empty memory,
/// and the dump ends with the call.
const SWI_VECTOR: u32 = 0x08;
const IRQ_VECTOR: u32 = 0x18;

struct TestRom {
    name: &'static str,
    image: &'static [u8],
    /// Which register the ROM leaves its result in.
    result: usize,
    /// How many frames it gets to finish.
    frames: u32,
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
    frames: FRAMES,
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
    frames: FRAMES,
    groups: &[(1, "logical"), (50, "shifts"), (100, "arithmetic"), (150, "branches"), (200, "memory")],
};

/// The save ROMs: each test is its own group, named after its comment in the source.
const SAVE_NONE: TestRom = TestRom {
    name: "save-none.gba",
    image: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/save-none.gba")),
    result: 12,
    frames: FRAMES,
    groups: &[(1, "no save type reads FF"), (2, "no save type reads FF, mirror")],
};

/// The tests `save/sram.asm` and `save/flash.asm` share, in order.
const SAVE_COMMON: [(u32, &str); 9] = [
    (1, "uninitialized memory"),
    (2, "mirror 1 (+0x10000)"),
    (3, "mirror 2 (+0x01000000)"),
    (4, "load half"),
    (5, "load word"),
    (6, "store half position"),
    (7, "store half just byte"),
    (8, "store word position"),
    (9, "store word just byte"),
];

const SAVE_SRAM: TestRom = TestRom {
    name: "save-sram.gba",
    image: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/save-sram.gba")),
    result: 12,
    frames: FRAMES,
    groups: &SAVE_COMMON,
};

const FLASH_GROUPS: [(u32, &str); 12] = [
    SAVE_COMMON[0],
    SAVE_COMMON[1],
    SAVE_COMMON[2],
    SAVE_COMMON[3],
    SAVE_COMMON[4],
    SAVE_COMMON[5],
    SAVE_COMMON[6],
    SAVE_COMMON[7],
    SAVE_COMMON[8],
    (10, "erase chip"),
    (11, "erase sector"),
    (12, "bank switching (128 KB)"),
];

const SAVE_FLASH64: TestRom = TestRom {
    name: "save-flash64.gba",
    image: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/save-flash64.gba")),
    result: 12,
    frames: FLASH_FRAMES,
    groups: &FLASH_GROUPS,
};

const SAVE_FLASH128: TestRom = TestRom {
    name: "save-flash128.gba",
    image: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/save-flash128.gba")),
    result: 12,
    frames: FLASH_FRAMES,
    groups: &FLASH_GROUPS,
};

/// Run `rom` and panic with the failure, and the trace leading to it, unless it passes.
fn run(rom: &TestRom) {
    if let Err(failure) = check(rom) {
        panic!("{failure}");
    }
}

/// Run `rom`: `Ok` if it passed; otherwise what failed, followed by a dump of the timeline.
fn check(rom: &TestRom) -> Result<(), String> {
    let mut gba = Gba::new(rom.image.to_vec());
    gba.enable_timeline(DUMP);
    gba.enable_profile(); // for the missing-hardware view in a failure's message
    gba.add_breakpoint(SWI_VECTOR);
    gba.add_breakpoint(IRQ_VECTOR);
    let mut bios_call = None;
    let mut frames = 0;
    while frames < rom.frames && bios_call.is_none() {
        match gba.run(u64::MAX) {
            Stop::FrameDone => frames += 1,
            Stop::Breakpoint(vector) => bios_call = Some(vector),
            Stop::StepLimit => unreachable!("no step limit given"),
            Stop::Watchpoint(_) => unreachable!("no watchpoints set"),
            Stop::Condition => unreachable!("no condition given"),
            // Nothing sends input here, so it would never wake.
            Stop::Stopped => return fail(rom, &gba, "entered Stop mode (HALTCNT bit 7): no input to wake it".to_string()),
        }
    }
    // The result register holds the failing test's number (it's set before the ROM calls the
    // BIOS to print it), or 0.
    let result = gba.cpu_state().registers[rom.result];
    if result != 0 {
        return fail(rom, &gba, format!("failed test {result} ({})", rom.group_of(result)));
    }
    if let Some(vector) = bios_call {
        return fail(rom, &gba, format!("result 0, but jumped to BIOS vector {vector:#04x} (no BIOS loaded)"));
    }
    // A pass must have finished: spinning in the final branch-to-self, so PC no longer moves.
    // Otherwise the 0 just means it never got as far as a failing test.
    let pc = gba.cpu_state().registers[15];
    gba.run(1);
    if gba.cpu_state().registers[15] != pc {
        return fail(rom, &gba, format!("not in its final idle loop after {} frames (PC {pc:#010x})", rom.frames));
    }
    Ok(())
}

/// A failure: the ROM, what went wrong, what it tried to use that isn't there, then the
/// timeline (last, so its final lines are the moments before the failure).
fn fail(rom: &TestRom, gba: &Gba, what: String) -> Result<(), String> {
    Err(format!("{}: {what}\nmissing hardware:\n{}\n{}", rom.name, gba.missing_hardware(), dump(gba)))
}

/// The timeline, one entry per line, oldest first.
fn dump(gba: &Gba) -> String {
    let lines: Vec<String> = gba.timeline().iter().map(|entry| entry.to_string()).collect();
    format!("timeline, oldest first ({} entries):\n{}", lines.len(), lines.join("\n"))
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

#[test]
fn save_none_rom_passes() {
    run(&SAVE_NONE);
}

#[test]
fn save_sram_rom_passes() {
    run(&SAVE_SRAM);
}

#[test]
fn save_flash64_rom_passes() {
    run(&SAVE_FLASH64);
}

#[test]
fn save_flash128_rom_passes() {
    run(&SAVE_FLASH128);
}

/// A failure's message carries the trace up to the BIOS call: checked with a tiny ROM that
/// "fails" test 5 the way the real ones do (result register set, then an SWI).
#[test]
fn a_failure_dumps_the_path_to_it() {
    const MOV_R12_5: u32 = 0xE3A0_C005; // mov r12, #5
    const SWI_0: u32 = 0xEF00_0000; // swi #0
    let image: Vec<u8> = [MOV_R12_5, SWI_0].iter().flat_map(|op| op.to_le_bytes()).collect();
    let rom = TestRom { name: "tiny", image: image.leak(), result: 12, frames: FRAMES, groups: &[(1, "tiny tests")] };
    let failure = check(&rom).expect_err("result register is 5");
    assert!(failure.starts_with("tiny: failed test 5 (tiny tests)\n"), "{failure}");
    let last_lines: Vec<&str> = failure.lines().rev().take(2).collect();
    assert!(last_lines[1].contains("cpu arm   0x08000000  e3a0c005"), "{failure}");
    assert!(last_lines[0].contains("cpu arm   0x08000004  ef000000"), "the SWI, last: {failure}");
}
