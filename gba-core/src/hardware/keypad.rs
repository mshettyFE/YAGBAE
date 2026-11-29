//! The keypad: the ten buttons as the program reads them (`KEYINPUT`), and the keypad
//! interrupt's setup (`KEYCNT`).
//!
//! A consumer: it only changes when the host presses or releases keys (`set_pressed`) or the
//! program writes `KEYCNT`. Values from GBATEK ("GBA Keypad Input").
//!
//! So far the registers; the interrupt comes next.

use super::io::ByteMask;
use crate::bitset::{BitSet, Member};
use crate::field::Field;

/// IO offsets of the keypad registers.
pub const KEYINPUT: u32 = 0x130;
pub const KEYCNT: u32 = 0x132;

/// A button. The discriminant is its bit in `KEYINPUT` and `KEYCNT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    A = 0,
    B = 1,
    Select = 2,
    Start = 3,
    Right = 4,
    Left = 5,
    Up = 6,
    Down = 7,
    R = 8,
    L = 9,
}

impl Key {
    /// Every button, in bit order.
    pub const ALL: [Key; 10] = [Key::A, Key::B, Key::Select, Key::Start, Key::Right, Key::Left, Key::Up, Key::Down, Key::R, Key::L];
}

impl Member for Key {
    const ALL: &'static [Key] = &Key::ALL;
    fn position(self) -> u32 {
        self as u32
    }
}

/// A set of buttons, in `KEYINPUT` / `KEYCNT`'s layout: bit n = `Key::ALL[n]`. What the host
/// says is held down (`Gba::set_keys`), and what `KEYCNT` watches.
pub type Keys = BitSet<Key>;

/// The bits that are keys, 0–9, in either register.
const KEYS: Field<u16> = Field::new(0, Key::ALL.len() as u32);

/// `KEYCNT`'s other fields.
const IRQ_ENABLE: Field<u16> = Field::bit(14);
/// 0: any watched key pressed (OR); 1: all of them (AND).
const ALL_KEYS: Field<u16> = Field::bit(15);
/// The bits that exist: the keys, and 14–15 (10–13 aren't used).
const CONTROL_BITS: u16 = KEYS.mask() | IRQ_ENABLE.mask() | ALL_KEYS.mask();
const _: () = assert!(CONTROL_BITS == 0xC3FF);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keypad {
    /// Held down, as the host last said.
    pressed: Keys,
    /// `KEYCNT`.
    control: u16,
}

impl Keypad {
    /// Read the register at IO `offset`. `KEYINPUT` is inverted: a pressed key reads 0.
    pub fn read(&self, offset: u32) -> u16 {
        match offset {
            KEYINPUT => KEYS.mask() & !self.pressed.bits(),
            KEYCNT => self.control,
            _ => unreachable!("no keypad register at IO offset {offset:#x}"),
        }
    }

    /// Write the register at IO `offset`. `KEYINPUT` is read-only: writes are ignored.
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask) {
        match offset {
            KEYINPUT => {}
            KEYCNT => self.control = mask.merge_writable(self.control, value, CONTROL_BITS),
            _ => unreachable!("no keypad register at IO offset {offset:#x}"),
        }
    }

    /// The keys held down from now on (the host's input). Bits that aren't keys are dropped.
    pub fn set_pressed(&mut self, keys: Keys) {
        self.pressed = Keys::from_bits(keys.bits() & KEYS.mask());
    }
}

#[cfg(test)]
mod tests;
