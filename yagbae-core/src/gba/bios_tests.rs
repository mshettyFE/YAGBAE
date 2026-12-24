//! Running a real BIOS: the open-source Cult-of-GBA BIOS (`tests/bios`, see `design/bios.md`).
//!
//! The boot equivalence check: booting with the BIOS ends where `skip_bios` starts, except for
//! the differences listed (and explained) here. Then `SWI`s through the BIOS, and a test ROM
//! after a real boot.

use super::*;
use crate::cpu::CARTRIDGE_ENTRY;

const BIOS: &[u8] = crate::BUILT_IN_BIOS;
const THUMB_GBA: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/roms/thumb.gba"));

const FRAME: u64 = 1232 * 228;

/// `rom`, booted by the BIOS from power-on, stopped before the cartridge's first instruction.
fn booted(rom: &[u8]) -> Gba {
    let mut gba = Gba::boot(rom.to_vec(), BIOS);
    gba.add_breakpoint(CARTRIDGE_ENTRY);
    for _ in 0..200 {
        if gba.run(u64::MAX) == Stop::Breakpoint(CARTRIDGE_ENTRY) {
            gba.remove_breakpoint(CARTRIDGE_ENTRY);
            return gba;
        }
    }
    panic!("the BIOS didn't reach the cartridge in 200 frames");
}

/// IO registers where the real boot and `skip_bios` differ, and why. Everything else in the IO
/// block reads the same.
///
/// `SOUND3CNT_L` (`0x070`) used to be here: this BIOS's `RegisterRamReset` writes `0x70`, which
/// the old plain storage kept. With the APU modelling `SOUNDCNT_X`, the BIOS's later disable
/// (`bit 7` clear) resets the PSG registers (`hardware/apu.rs`), so both boots read 0.
const IO_DIFFERENCES: [(u32, &str); 4] = [
    (0x004, "DISPSTAT: its flags depend on the line the boot ended on"),
    (0x006, "VCOUNT: the line the boot ended on"),
    (
        0x158,
        "JOYSTAT: RegisterRamReset clears JOY_TRANS, and writing JOY_TRANS sets bit 1 (GBATEK); whether the official BIOS's does is unknown, so skip_bios leaves it 0",
    ),
    (0x300, "POSTFLG: this BIOS doesn't set it; the official one does (GBATEK), and skip_bios follows that"),
];

/// Where the memory regions are, for comparing them.
const MEMORY: [(&str, u32, u32); 5] = [
    ("EWRAM", 0x0200_0000, 256 * 1024),
    ("IWRAM", 0x0300_0000, 32 * 1024),
    ("palette", 0x0500_0000, 1024),
    ("VRAM", 0x0600_0000, 96 * 1024),
    ("OAM", 0x0700_0000, 1024),
];

/// The addresses in `region` whose words differ between `a` and `b`.
fn differing_words(a: &Gba, b: &Gba, (_, start, len): (&str, u32, u32)) -> Vec<u32> {
    (0..len).step_by(4).map(|offset| start + offset).filter(|&addr| a.peek32(addr) != b.peek32(addr)).collect()
}

/// The boot ends where `skip_bios` starts: CPU (registers, every bank, PSRs, pipeline), memory,
/// interrupts, timers and IO all the same, apart from `IO_DIFFERENCES` and OAM (see below).
/// Exactly those: a new difference fails, and so does a listed one that went away.
#[test]
fn booting_ends_where_skip_bios_starts() {
    let booted = booted(THUMB_GBA);
    let skipped = Gba::with_bios(THUMB_GBA.to_vec(), BIOS);
    assert_eq!(booted.cpu_state(), skipped.cpu_state());
    assert_eq!(booted.interrupt_state(), skipped.interrupt_state());
    assert_eq!(booted.timer_state(), skipped.timer_state());
    assert_eq!((booted.halted(), skipped.halted()), (false, false));

    let differing: Vec<u32> = (0..0x400).step_by(2).filter(|&offset| booted.peek16(0x0400_0000 + offset) != skipped.peek16(0x0400_0000 + offset)).collect();
    assert_eq!(differing, IO_DIFFERENCES.map(|(offset, _)| offset), "IO halfwords that differ");

    for region in MEMORY {
        let differing = differing_words(&booted, &skipped, region);
        if region.0 == "OAM" {
            // This BIOS's RegisterRamReset never clears OAM, its highest flag: its loop's
            // `lsrs r3, #1; beq return` returns as the OAM flag shifts out (r3 is then 0), before
            // `bcc` would act on it. So the boot screen's sprites are left behind. Upstream bug.
            assert!(!differing.is_empty(), "OAM: the BIOS bug fixed? Then OAM should match too");
        } else {
            assert_eq!(differing, [], "{}", region.0);
        }
    }
}

/// The boot takes about a second (the boot screen), and gets there through the BIOS's own
/// `swi_Halt` waits for VBlank (`HALTCNT` with `IME` off).
#[test]
fn the_boot_takes_about_a_second() {
    let frames = booted(THUMB_GBA).cycles() / FRAME;
    assert!((30..120).contains(&frames), "{frames} frames");
}

/// A program's `swi` runs the BIOS's code: `Div` (`swi 6`) leaves the quotient, the remainder
/// and the quotient's magnitude in r0, r1, r3.
#[test]
fn an_swi_runs_the_bios() {
    const MOV_R0_100: u32 = 0xE3A0_0064; // mov r0, #100
    const MOV_R1_7: u32 = 0xE3A0_1007; // mov r1, #7
    const SWI_DIV: u32 = 0xEF06_0000; // swi #0x60000 (ARM: the number in bits 16–23)
    const B_SELF: u32 = 0xEAFF_FFFE;
    let rom: Vec<u8> = [MOV_R0_100, MOV_R1_7, SWI_DIV, B_SELF].iter().flat_map(|op| op.to_le_bytes()).collect();
    let mut gba = Gba::with_bios(rom, BIOS);
    gba.add_breakpoint(CARTRIDGE_ENTRY + 12);
    assert_eq!(gba.run(10_000), Stop::Breakpoint(CARTRIDGE_ENTRY + 12), "back from the BIOS");
    let registers = gba.cpu_state().registers;
    assert_eq!((registers[0], registers[1], registers[3]), (14, 2, 14));
}

/// The BIOS's `Halt` (`swi 2`) halts through `HALTCNT` until an enabled interrupt: here a timer
/// overflow, `IME` off, so the program carries on after the call.
#[test]
fn the_bios_halt_waits_for_an_interrupt() {
    const SWI_HALT: u32 = 0xEF02_0000; // swi #0x20000
    const B_SELF: u32 = 0xEAFF_FFFE;
    let rom: Vec<u8> = [SWI_HALT, B_SELF].iter().flat_map(|op| op.to_le_bytes()).collect();
    let mut gba = Gba::with_bios(rom, BIOS);
    gba.poke16(0x0400_0200, 1 << 3); // IE: timer 0
    gba.poke16(0x0400_0100, 0x0000); // reload 0: 65536 cycles
    gba.poke16(0x0400_0102, 1 << 7 | 1 << 6);
    let overflow = gba.cycles() + 0x1_0000;
    gba.add_breakpoint(CARTRIDGE_ENTRY + 4);
    assert_eq!(gba.run(100_000), Stop::Breakpoint(CARTRIDGE_ENTRY + 4), "back from the BIOS");
    assert!(gba.cycles() >= overflow, "returned only after the overflow ({} < {overflow})", gba.cycles());
}

/// The THUMB test ROM still passes after a real boot (it starts from the BIOS's state, not
/// `skip_bios`'s): R7 is 0 and it's spinning in its final loop.
#[test]
fn the_thumb_rom_passes_after_a_real_boot() {
    let mut gba = booted(THUMB_GBA);
    for _ in 0..10 {
        gba.run_frame();
    }
    assert_eq!(gba.cpu_state().registers[7], 0, "result register");
    let pc = gba.cpu_state().registers[15];
    gba.run(1);
    assert_eq!(gba.cpu_state().registers[15], pc, "in its final loop");
}
