//! The console: skip-BIOS start, running a ROM program, and frame boundaries.

use super::*;
use crate::cpu::Reg;

const LINE: u64 = 1232;
const FRAME: u64 = LINE * 228;

/// ARM opcodes, little-endian, as a ROM image.
fn rom(opcodes: &[u32]) -> Vec<u8> {
    opcodes.iter().flat_map(|op| op.to_le_bytes()).collect()
}

const MOV_R0_1: u32 = 0xE3A0_0001; // mov r0, #1
const ADD_R0_R0_1: u32 = 0xE280_0001; // add r0, r0, #1
const B_SELF: u32 = 0xEAFF_FFFE; // b .

#[test]
fn starts_at_the_cartridge_in_system_mode() {
    let gba = Gba::new(rom(&[B_SELF]));
    assert_eq!(gba.register(Reg::SP), 0x0300_7F00, "System mode's stack pointer");
    assert_eq!(gba.register(Reg::PC), 0x0800_0008, "pipeline filled from 0x0800_0000");
}

#[test]
fn runs_a_rom_program() {
    let mut gba = Gba::new(rom(&[MOV_R0_1, ADD_R0_R0_1, ADD_R0_R0_1, B_SELF]));
    for _ in 0..3 {
        gba.step();
    }
    assert_eq!(gba.register(Reg::R0), 3);
    // Then it spins on the branch-to-self.
    for _ in 0..10 {
        gba.step();
    }
    assert_eq!((gba.register(Reg::R0), gba.register(Reg::PC)), (3, 0x0800_000C + 8));
}

/// The first frame ends when VBlank starts (line 160); after that, every frame is a whole
/// frame's worth of cycles (to within one instruction, the granularity of the loop).
#[test]
fn run_frame_stops_at_each_vblank() {
    let mut gba = Gba::new(rom(&[B_SELF]));
    gba.run_frame();
    let first = gba.cycles();
    const WIGGLE_ROOM:u64 = 20;
    assert!((160 * LINE..160 * LINE + WIGGLE_ROOM).contains(&first), "first frame ended at {first}");
    for frame in 1..=3 {
        gba.run_frame();
        let at = gba.cycles();
        assert!((160 * LINE + frame * FRAME..160 * LINE + frame * FRAME + WIGGLE_ROOM).contains(&at), "frame {frame} ended at {at}");
    }
}
