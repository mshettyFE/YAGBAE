//! The access path: routing, mirroring, alignment, per-region write quirks, timing.

use super::*;
use crate::bus::Access::{NonSeq, Seq};

fn read32(hw: &mut Hardware, addr: u32) -> u32 {
    hw.read32(addr, NonSeq).value
}

/// Every writable RAM keeps what's written to it, at its first and last word and through a
/// mirror.
#[test]
fn ram_regions_round_trip_and_mirror() {
    // (start, period)
    let cases = [(0x0200_0000, 256 * KB), (0x0300_0000, 32 * KB), (0x0500_0000, KB), (0x0700_0000, KB)];
    let mut hw = Hardware::default();
    for (start, period) in cases {
        hw.write32(start, 0x1122_3344, NonSeq);
        hw.write32(start + period - 4, 0x5566_7788, NonSeq);
        assert_eq!(read32(&mut hw, start), 0x1122_3344, "{start:#x}");
        assert_eq!(read32(&mut hw, start + period - 4), 0x5566_7788, "{start:#x} last word");
        assert_eq!(read32(&mut hw, start + 3 * period), 0x1122_3344, "{start:#x} mirror");
    }
}

#[test]
fn little_endian_and_misaligned_accesses_are_forced_down() {
    let mut hw = Hardware::default();
    hw.write32(0x0300_0010, 0xAABB_CCDD, NonSeq);
    assert_eq!(hw.read8(0x0300_0010, NonSeq).value, 0xDD);
    assert_eq!(hw.read16(0x0300_0012, NonSeq).value, 0xAABB);
    assert_eq!(hw.read16(0x0300_0013, NonSeq).value, 0xAABB);
    assert_eq!(read32(&mut hw, 0x0300_0013), 0xAABB_CCDD);
    hw.write16(0x0300_0011, 0x1234, NonSeq);
    assert_eq!(read32(&mut hw, 0x0300_0010), 0xAABB_1234);
}

#[test]
fn vram_folds_its_last_32k_onto_the_32k_before() {
    let mut hw = Hardware::default();
    hw.write32(0x0601_0000, 0xCAFE_F00D, NonSeq);
    assert_eq!(read32(&mut hw, 0x0601_8000), 0xCAFE_F00D, "0x18000 mirrors 0x10000");
    assert_eq!(read32(&mut hw, 0x0603_8000), 0xCAFE_F00D, "and again one 128 KB period up");
    hw.write32(0x0601_FFFC, 0x1234_5678, NonSeq);
    assert_eq!(read32(&mut hw, 0x0601_7FFC), 0x1234_5678);
}

#[test]
fn byte_writes_to_video_memory() {
    let mut hw = Hardware::default();
    // Palette RAM and background VRAM: the byte lands in both halves of its halfword.
    hw.write8(0x0500_0003, 0xAB, NonSeq);
    assert_eq!(read32(&mut hw, 0x0500_0000), 0xABAB_0000);
    hw.write8(0x0600_0000, 0xCD, NonSeq);
    assert_eq!(read32(&mut hw, 0x0600_0000), 0x0000_CDCD);
    // Object VRAM and OAM: ignored.
    hw.write8(0x0601_0000, 0xEF, NonSeq);
    assert_eq!(read32(&mut hw, 0x0601_0000), 0);
    hw.write8(0x0700_0000, 0xEF, NonSeq);
    assert_eq!(read32(&mut hw, 0x0700_0000), 0);
    // Halfword writes are unaffected.
    hw.write16(0x0700_0002, 0x1234, NonSeq);
    assert_eq!(read32(&mut hw, 0x0700_0000), 0x1234_0000);
}

#[test]
fn bios_and_rom_are_read_only() {
    let mut hw = Hardware::default();
    hw.load_bios(&[0x11, 0x22, 0x33, 0x44]);
    hw.load_rom(vec![0x55, 0x66, 0x77, 0x88]);
    hw.write32(0x0000_0000, 0, NonSeq);
    hw.write32(0x0800_0000, 0, NonSeq);
    assert_eq!(read32(&mut hw, 0x0000_0000), 0x4433_2211);
    assert_eq!(read32(&mut hw, 0x0800_0000), 0x8877_6655);
}

#[test]
fn every_rom_window_sees_the_same_rom() {
    let mut hw = Hardware::default();
    hw.load_rom(vec![0x55, 0x66, 0x77, 0x88]);
    for window in [0x0800_0000, 0x0A00_0000, 0x0C00_0000] {
        assert_eq!(read32(&mut hw, window), 0x8877_6655, "{window:#x}");
    }
}

/// Past the end of the ROM, each halfword reads as its offset / 2.
#[test]
fn reads_past_the_rom_return_the_address() {
    let mut hw = Hardware::default();
    hw.load_rom(vec![0; 0x100]);
    assert_eq!(hw.read16(0x0800_0100, NonSeq).value, 0x0080);
    assert_eq!(read32(&mut hw, 0x0800_0200), 0x0101_0100);
    assert_eq!(hw.read8(0x0800_0201, NonSeq).value, 0x01, "high byte of the halfword 0x0100");
    // Only the low 16 bits of offset / 2 appear.
    assert_eq!(hw.read16(0x0802_0004, NonSeq).value, 0x0002);
}

#[test]
fn save_memory_is_8_bit() {
    let mut hw = Hardware::default();
    hw.write8(0x0E00_0001, 0x5A, NonSeq);
    assert_eq!(hw.read8(0x0E00_0001, NonSeq).value, 0x5A);
    assert_eq!(hw.read16(0x0E00_0001, NonSeq).value, 0x5A5A, "the byte repeated");
    assert_eq!(read32(&mut hw, 0x0E00_0001), 0x5A5A_5A5A);
    assert_eq!(read32(&mut hw, 0x0E01_0001), 0x5A5A_5A5A, "64 KB mirror");
}

#[test]
fn unmapped_addresses_read_open_bus_and_ignore_writes() {
    let mut hw = Hardware::default();
    for addr in [0x0000_4000, 0x0100_0000, 0x0400_0400, 0x1000_0000, 0xFFFF_FFFC] {
        hw.write32(addr, 0xFFFF_FFFF, NonSeq);
        let read = hw.read32(addr, NonSeq);
        assert_eq!((read.value, read.cycles), (OPEN_BUS, 1), "{addr:#010x}");
    }
}

#[test]
fn accesses_cost_cycles_and_advance_time() {
    let mut hw = Hardware::default();
    assert_eq!(hw.read32(0x0300_0000, NonSeq).cycles, 1, "IWRAM");
    assert_eq!(hw.read32(0x0200_0000, NonSeq).cycles, 6, "EWRAM word: two 3-cycle accesses");
    assert_eq!(hw.write16(0x0200_0000, 0, Seq).cycles, 3);
    assert_eq!(hw.read16(0x0800_0002, Seq).cycles, 3, "ROM window 0 sequential, reset");
    hw.internal_cycles(2);
    assert_eq!(hw.scheduler.now, 1 + 6 + 3 + 3 + 2);
}
