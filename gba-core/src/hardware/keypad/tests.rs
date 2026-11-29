//! The registers: `KEYINPUT` (inverted, read-only) and `KEYCNT` (read-back), through the bus.

use super::*;
use crate::bus::{Access, Bus};
use crate::hardware::Hardware;

const KEYINPUT_ADDR: u32 = 0x0400_0000 + KEYINPUT;
const KEYCNT_ADDR: u32 = 0x0400_0000 + KEYCNT;

fn read16(hw: &mut Hardware, addr: u32) -> u16 {
    hw.read16(addr, Access::NonSeq).value
}

/// Each key at its GBATEK bit: A, B, Select, Start, Right, Left, Up, Down, R, L.
#[test]
fn each_key_has_its_bit() {
    let positions: Vec<u32> = Key::ALL.iter().map(|key| key.position()).collect();
    assert_eq!(positions, (0..10).collect::<Vec<u32>>());
    assert_eq!((Key::Start as u16, Key::L as u16), (3, 9));
}

/// Nothing held at power-on: every key reads 1 (released); bits 10–15 read 0.
#[test]
fn keyinput_reads_all_released_at_power_on() {
    assert_eq!(read16(&mut Hardware::default(), KEYINPUT_ADDR), 0x03FF);
}

/// A held key reads 0, the rest 1.
#[test]
fn held_keys_read_0() {
    let mut hw = Hardware::default();
    hw.set_keys([Key::A, Key::Start, Key::L].into_iter().collect());
    assert_eq!(read16(&mut hw, KEYINPUT_ADDR), 0x03FF & !(1 << 0 | 1 << 3 | 1 << 9));
    hw.set_keys(Keys::default());
    assert_eq!(read16(&mut hw, KEYINPUT_ADDR), 0x03FF, "released again");
}

#[test]
fn keyinput_ignores_writes() {
    let mut hw = Hardware::default();
    hw.write16(KEYINPUT_ADDR, 0, Access::NonSeq);
    assert_eq!(read16(&mut hw, KEYINPUT_ADDR), 0x03FF);
}

/// `KEYCNT` reads back the bits that exist (keys, 14, 15), and a byte write changes one byte.
#[test]
fn keycnt_reads_back_the_bits_that_exist() {
    let mut hw = Hardware::default();
    hw.write16(KEYCNT_ADDR, 0xFFFF, Access::NonSeq);
    assert_eq!(read16(&mut hw, KEYCNT_ADDR), 0xC3FF);
    hw.write8(KEYCNT_ADDR, 0x05, Access::NonSeq);
    assert_eq!(read16(&mut hw, KEYCNT_ADDR), 0xC305);
}
