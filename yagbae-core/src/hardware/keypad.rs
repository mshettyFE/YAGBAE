//! The keypad: the ten buttons as the program reads them (`KEYINPUT`), and the keypad
//! interrupt's setup (`KEYCNT`).
//!
//! A consumer: it only changes when the host presses or releases keys (`set_pressed`) or the
//! program writes `KEYCNT`. Values from GBATEK ("GBA Keypad Input").
//!
//! The interrupt is requested when its condition becomes true: checked on both kinds of change,
//! never with time. See `design/keypad.md`.

use super::interrupts::{Interrupt, Interrupts};
use super::io::ByteMask;
use crate::bitset::{BitSet, Member};
use crate::field::Field;
use crate::state::KeypadState;

/// IO offsets of the keypad registers.
pub const KEYINPUT: u32 = 0x130;
pub const KEYCNT: u32 = 0x132;

/// A button. The discriminant is its bit in `KEYINPUT` and `KEYCNT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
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

impl Button {
    /// Every button, in bit order.
    pub const ALL: [Button; 10] =
        [Button::A, Button::B, Button::Select, Button::Start, Button::Right, Button::Left, Button::Up, Button::Down, Button::R, Button::L];

    /// The button's name, as the host and a debugger write it: `A`, `B`, `L`, `R`, `Start`,
    /// `Select`, `Up`, `Down`, `Left`, `Right`.
    pub const fn name(self) -> &'static str {
        match self {
            Button::A => "A",
            Button::B => "B",
            Button::Select => "Select",
            Button::Start => "Start",
            Button::Right => "Right",
            Button::Left => "Left",
            Button::Up => "Up",
            Button::Down => "Down",
            Button::R => "R",
            Button::L => "L",
        }
    }

    /// The button `name` names, as [`Button::name`] writes it, or `None`.
    pub fn from_name(name: &str) -> Option<Button> {
        Button::ALL.into_iter().find(|button| button.name() == name)
    }
}

impl Member for Button {
    const ALL: &'static [Button] = &Button::ALL;
    fn position(self) -> u32 {
        self as u32
    }
}

/// A set of buttons, in `KEYINPUT` / `KEYCNT`'s layout: bit n = `Button::ALL[n]`. What the host
/// says is held down (`Gba::set_keys`), and what `KEYCNT` watches.
pub type Keys = BitSet<Button>;

/// Why a button-set word couldn't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeysError {
    /// The word names no button.
    UnknownButton(String),
}

impl std::fmt::Display for KeysError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeysError::UnknownButton(name) => write!(f, "unknown button `{name}`"),
        }
    }
}

impl std::error::Error for KeysError {}

/// `A+B` for the buttons held, or `-` for none: the canonical text form (the timeline's
/// `input held A+B`, an input log's `+280896 A+B`).
impl std::fmt::Display for BitSet<Button> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_empty() {
            return f.write_str("-");
        }
        let names: Vec<&str> = self.iter().map(Button::name).collect();
        f.write_str(&names.join("+"))
    }
}

impl std::str::FromStr for BitSet<Button> {
    type Err = KeysError;

    fn from_str(word: &str) -> Result<Self, KeysError> {
        if word == "-" {
            return Ok(BitSet::default());
        }
        let mut keys = BitSet::default();
        for name in word.split('+') {
            keys.insert(Button::from_name(name).ok_or_else(|| KeysError::UnknownButton(name.to_string()))?);
        }
        Ok(keys)
    }
}

/// The bits that are keys, 0–9, in either register.
const KEYS: Field<u16> = Field::new(0, Button::ALL.len() as u32);

/// `KEYCNT`'s other fields.
const IRQ_ENABLE: Field<u16> = Field::bit(14);
/// 0: any watched key pressed (OR); 1: all of them (AND).
const ALL_KEYS: Field<u16> = Field::bit(15);
/// The bits that exist: the keys, and 14–15 (10–13 aren't used).
const CONTROL_BITS: u16 = KEYS.mask() | IRQ_ENABLE.mask() | ALL_KEYS.mask();
const _: () = assert!(CONTROL_BITS == 0xC3FF);

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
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

    /// Write the register at IO `offset`. `KEYINPUT` is read-only: writes are ignored. A
    /// `KEYCNT` write can make the interrupt's condition true (the keys already held).
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, interrupts: &mut Interrupts) {
        match offset {
            KEYINPUT => {}
            KEYCNT => self.change(interrupts, |keypad| keypad.control = mask.merge_writable(keypad.control, value, CONTROL_BITS)),
            _ => unreachable!("no keypad register at IO offset {offset:#x}"),
        }
    }

    /// The keys held down from now on (the host's input). Bits that aren't keys are dropped.
    pub fn set_pressed(&mut self, keys: Keys, interrupts: &mut Interrupts) {
        self.change(interrupts, |keypad| keypad.pressed = Keys::from_bits(keys.bits() & KEYS.mask()));
    }

    /// The keys held down, as the host last said.
    pub fn held(&self) -> Keys {
        self.pressed
    }

    /// The keypad as it is now, for snapshots.
    pub fn state(&self) -> KeypadState {
        KeypadState {
            held: self.pressed,
            keyinput: self.read(KEYINPUT),
            control: self.control,
            watched: Keys::from_bits(self.control & KEYS.mask()),
            irq: IRQ_ENABLE.flag(self.control),
            all_watched: ALL_KEYS.flag(self.control),
            condition: self.condition(),
        }
    }

    /// Whether the interrupt's condition holds: enabled, and the watched keys pressed.
    /// Watching no keys never holds, AND included.
    pub fn condition(&self) -> bool {
        let watched = Keys::from_bits(self.control & KEYS.mask());
        let held = watched.intersection(self.pressed);
        let met = if ALL_KEYS.flag(self.control) { held == watched } else { !held.is_empty() };
        IRQ_ENABLE.flag(self.control) && !watched.is_empty() && met
    }

    /// Apply `update`, and request the interrupt if that made its condition true.
    fn change(&mut self, interrupts: &mut Interrupts, update: impl FnOnce(&mut Keypad)) {
        let before = self.condition();
        update(self);
        if !before && self.condition() {
            interrupts.request(Interrupt::Keypad);
        }
    }
}

#[cfg(test)]
mod tests;
