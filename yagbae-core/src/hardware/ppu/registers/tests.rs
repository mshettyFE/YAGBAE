//! The LCD registers' mechanics through the bus: what each halfword keeps of a write, and what
//! a read returns. Expected values are written out from `design/ppu.md`'s table, not from the
//! masks in `registers.rs`, so the two check each other.

use super::*;
use crate::bus::{Access, Bus};
use crate::hardware::Hardware;
use crate::hardware::ppu::test_support::{BG3Y, IO};

fn read16(hw: &mut Hardware, offset: u32) -> u16 {
    hw.read16(IO + offset, Access::NonSeq).value
}

fn write16(hw: &mut Hardware, offset: u32, value: u16) {
    hw.write16(IO + offset, value, Access::NonSeq);
}

/// What `stored` keeps of a write of `0xFFFF` at `offset`: the doc table's "writable bits",
/// from code that isn't the BIOS.
fn kept_of_all_ones(offset: u32) -> u16 {
    match offset {
        0x000 => 0xFFF7,                         // DISPCNT: not bit 3
        0x002 => 0x0001,                         // green swap
        0x008 | 0x00A => 0xDFFF,                 // BG0CNT, BG1CNT: no bit 13
        0x00C | 0x00E => 0xFFFF,                 // BG2CNT, BG3CNT
        0x010..=0x01E => 0x01FF,                 // scroll
        0x02A | 0x02E | 0x03A | 0x03E => 0x0FFF, // reference points' high halves
        0x020..=0x046 => 0xFFFF,                 // affine matrices, reference points' low halves, window edges
        0x048 | 0x04A => 0x3F3F,                 // WININ, WINOUT
        0x04C => 0xFFFF,                         // MOSAIC
        0x050 => 0x3FFF,                         // BLDCNT
        0x052 => 0x1F1F,                         // BLDALPHA
        0x054 => 0x001F,                         // BLDY
        0x04E | 0x056 => 0x0000,                 // not used
        _ => unreachable!("not an LCD register this test covers: {offset:#x}"),
    }
}

/// Whether a read returns what's stored (the doc table's "R/W").
fn readable(offset: u32) -> bool {
    matches!(offset, 0x000 | 0x002 | 0x008..=0x00E | 0x048 | 0x04A | 0x050 | 0x052)
}

/// Every LCD halfword but `DISPSTAT` and `VCOUNT`, whose reads add the timing's flags and line
/// (tested below, and in `ppu/tests.rs`).
fn offsets() -> impl Iterator<Item = u32> {
    (LCD_FIRST..=LCD_LAST).step_by(2).filter(|&offset| offset != 0x004 && offset != 0x006)
}

/// Writing all ones keeps each register's writable bits, readable or not.
#[test]
fn a_write_keeps_the_bits_that_exist() {
    for offset in offsets() {
        let mut hw = Hardware::default();
        write16(&mut hw, offset, 0xFFFF);
        assert_eq!(hw.state.ppu.lcd.stored[offset as usize / 2], kept_of_all_ones(offset), "{offset:#05x}");
    }
}

/// Readable registers read back what they kept; write-only and unused ones read 0.
#[test]
fn reads_return_the_register_only_if_readable() {
    for offset in offsets() {
        let mut hw = Hardware::default();
        write16(&mut hw, offset, 0xFFFF);
        let expected = if readable(offset) { kept_of_all_ones(offset) } else { 0 };
        assert_eq!(read16(&mut hw, offset), expected, "{offset:#05x}");
    }
}

/// The whole block belongs to the PPU now: nothing falls through to plain IO storage, which
/// would read a write-only register back.
#[test]
fn write_only_registers_dont_echo() {
    let mut hw = Hardware::default();
    write16(&mut hw, 0x010, 0x0123); // BG0HOFS
    assert_eq!(read16(&mut hw, 0x010), 0);
    assert_eq!(hw.peek::<u16>(IO + 0x010), 0, "peek reads as the bus does");
}

/// A reference point is write-only: `BG3Y` keeps the write, but a read is open bus, not the
/// value.
#[test]
fn reading_bg3y_is_write_only() {
    let mut hw = Hardware::default();
    hw.write32(BG3Y, 0x1234_5678, Access::NonSeq);
    assert_eq!((hw.state.ppu.lcd.stored[0x03C / 2], hw.state.ppu.lcd.stored[0x03E / 2]), (0x5678, 0x0234), "the write landed (the high half keeps 12 bits)");
    assert_eq!(hw.read32(BG3Y, Access::NonSeq).value, 0, "write-only: open bus, and the lines are zero");
}

/// A word write sets both halves of a reference point; the high half keeps 12 bits.
#[test]
fn a_word_write_sets_both_halves() {
    let mut hw = Hardware::default();
    hw.write32(IO + 0x028, 0xFFFF_FFFF, Access::NonSeq); // BG2X
    assert_eq!((hw.state.ppu.lcd.stored[0x028 / 2], hw.state.ppu.lcd.stored[0x02A / 2]), (0xFFFF, 0x0FFF));
}

/// A byte write changes one byte.
#[test]
fn a_byte_write_changes_one_byte() {
    let mut hw = Hardware::default();
    write16(&mut hw, 0x048, 0x3F3F); // WININ
    hw.write8(IO + 0x049, 0x00, Access::NonSeq);
    assert_eq!(read16(&mut hw, 0x048), 0x003F);
}

/// `DISPCNT` bit 3 changes only while the CPU runs BIOS code (its latest fetch from the BIOS),
/// and a later write from elsewhere leaves it as it was.
#[test]
fn dispcnt_bit_3_only_from_bios_code() {
    let mut hw = Hardware::default();
    write16(&mut hw, 0x000, 0x0008);
    assert_eq!(read16(&mut hw, 0x000), 0, "not from cartridge code");
    hw.fetch32(0x0000_0000, Access::NonSeq);
    write16(&mut hw, 0x000, 0x0008);
    assert_eq!(read16(&mut hw, 0x000), 0x0008, "from BIOS code");
    hw.fetch32(0x0300_0000, Access::NonSeq);
    write16(&mut hw, 0x000, 0x0000);
    assert_eq!(read16(&mut hw, 0x000), 0x0008, "kept: IWRAM code can't clear it");
}

/// `DISPSTAT` keeps its enables and LYC in the register file (all but bits 0–2 and 6–7);
/// `VCOUNT` keeps nothing, and a write to it changes nothing.
#[test]
fn dispstat_and_vcount_store_only_what_can_be_written() {
    let mut hw = Hardware::default();
    write16(&mut hw, 0x004, 0xFFFF);
    write16(&mut hw, 0x006, 0xFFFF);
    assert_eq!(hw.state.ppu.lcd.stored[0x004 / 2], 0xFF38, "DISPSTAT: IRQ enables, LYC");
    assert_eq!(hw.state.ppu.lcd.stored[0x006 / 2], 0x0000, "VCOUNT");
    assert_eq!(read16(&mut hw, 0x006), 0, "still line 0");
    assert_eq!(read16(&mut hw, 0x004) & 0xFF38, 0xFF38, "DISPSTAT reads the stored bits back");
}

/// Each background's registers, from GBATEK's I/O map: `BG0CNT`–`BG3CNT` at 0x008–0x00E, and
/// `BGnHOFS` / `BGnVOFS` pairs at 0x010–0x01E.
#[test]
fn per_background_register_offsets() {
    assert_eq!([bgcnt(0), bgcnt(1), bgcnt(2), bgcnt(3)], [0x008, 0x00A, 0x00C, 0x00E]);
    assert_eq!([hofs(0), hofs(1), hofs(2), hofs(3)], [0x010, 0x014, 0x018, 0x01C]);
    assert_eq!([vofs(0), vofs(1), vofs(2), vofs(3)], [0x012, 0x016, 0x01A, 0x01E]);
}
