//! The registers, `KEYINPUT` (inverted, read-only) and `KEYCNT` (read-back), through the bus;
//! then the interrupt.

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
    let positions: Vec<u32> = Button::ALL.iter().map(|key| key.position()).collect();
    assert_eq!(positions, (0..10).collect::<Vec<u32>>());
    assert_eq!((Button::Start as u16, Button::L as u16), (3, 9));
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
    hw.set_keys([Button::A, Button::Start, Button::L].into_iter().collect());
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

/// The keypad interrupt: when it's requested, from the console's side (`IF` bit 12).
mod interrupt {
    use super::*;

    const IF_ADDR: u32 = 0x0400_0202;
    const KEYPAD_IRQ: u16 = 1 << 12;
    const IRQ_ENABLE: u16 = 1 << 14;
    const AND: u16 = 1 << 15;

    fn keys(keys: &[Button]) -> Keys {
        keys.iter().copied().collect()
    }

    /// A console with `KEYCNT` set to `control`.
    fn watching(control: u16) -> Hardware {
        let mut hw = Hardware::default();
        hw.write16(KEYCNT_ADDR, control, Access::NonSeq);
        hw
    }

    fn requested(hw: &mut Hardware) -> bool {
        read16(hw, IF_ADDR) & KEYPAD_IRQ != 0
    }

    /// Acknowledge it, as a handler would (write 1 to the `IF` bit).
    fn acknowledge(hw: &mut Hardware) {
        hw.write16(IF_ADDR, KEYPAD_IRQ, Access::NonSeq);
    }

    /// OR: any watched key requests it; an unwatched one doesn't.
    #[test]
    fn or_requests_on_any_watched_key() {
        let mut hw = watching(IRQ_ENABLE | 1 << Button::A as u16 | 1 << Button::B as u16);
        hw.set_keys(keys(&[Button::Start]));
        assert!(!requested(&mut hw), "Start isn't watched");
        hw.set_keys(keys(&[Button::Start, Button::B]));
        assert!(requested(&mut hw), "B is");
    }

    /// AND: only once every watched key is held.
    #[test]
    fn and_requests_only_with_all_watched_keys() {
        let mut hw = watching(IRQ_ENABLE | AND | 1 << Button::A as u16 | 1 << Button::B as u16);
        hw.set_keys(keys(&[Button::A, Button::Start]));
        assert!(!requested(&mut hw), "B missing");
        hw.set_keys(keys(&[Button::A, Button::B]));
        assert!(requested(&mut hw));
    }

    /// With the IRQ enable bit off, nothing is requested.
    #[test]
    fn disabled_never_requests() {
        let mut hw = watching(1 << Button::A as u16);
        hw.set_keys(keys(&[Button::A]));
        assert!(!requested(&mut hw));
    }

    /// AND watching no keys never requests, even with keys held (a choice, *verify*: it could
    /// be vacuously true). OR watching none can't hold anyway.
    #[test]
    fn watching_no_keys_never_requests() {
        for condition in [0, AND] {
            let mut hw = Hardware::default();
            hw.set_keys(keys(&[Button::A]));
            hw.write16(KEYCNT_ADDR, IRQ_ENABLE | condition, Access::NonSeq);
            hw.set_keys(Keys::default());
            assert!(!requested(&mut hw), "{condition:#x}");
        }
    }

    /// Keys kept held (set again, as a frontend does every frame) don't request again once
    /// acknowledged; releasing and pressing again does.
    #[test]
    fn holding_requests_once() {
        let mut hw = watching(IRQ_ENABLE | 1 << Button::A as u16);
        hw.set_keys(keys(&[Button::A]));
        acknowledge(&mut hw);
        hw.set_keys(keys(&[Button::A]));
        hw.set_keys(keys(&[Button::A, Button::B]));
        assert!(!requested(&mut hw), "still held: no new request");
        hw.set_keys(Keys::default());
        hw.set_keys(keys(&[Button::A]));
        assert!(requested(&mut hw), "pressed again");
    }

    /// A `KEYCNT` write that finds the keys already held requests it (a choice, *verify*);
    /// writing the same value again doesn't.
    #[test]
    fn a_keycnt_write_with_the_keys_held_requests() {
        let mut hw = Hardware::default();
        hw.set_keys(keys(&[Button::L]));
        assert!(!requested(&mut hw), "not enabled yet");
        let control = IRQ_ENABLE | 1 << Button::L as u16;
        hw.write16(KEYCNT_ADDR, control, Access::NonSeq);
        assert!(requested(&mut hw), "enabled with L held");
        acknowledge(&mut hw);
        hw.write16(KEYCNT_ADDR, control, Access::NonSeq);
        assert!(!requested(&mut hw), "rewritten unchanged");
    }
}

/// The snapshot: held keys, `KEYINPUT` as read, `KEYCNT` decoded, and whether the condition
/// holds. `irq` and `all_watched` take turns being the one set, so neither can be read from
/// the other's bit.
#[test]
fn the_snapshot_decodes_keycnt() {
    const WATCH_A_B: u16 = 1 << Button::A as u16 | 1 << Button::B as u16;
    let mut hw = Hardware::default();
    hw.write16(KEYCNT_ADDR, 1 << 14 | WATCH_A_B, Access::NonSeq); // IRQ, OR
    hw.set_keys([Button::A].into_iter().collect());
    assert_eq!(
        hw.keypad_state(),
        KeypadState {
            held: [Button::A].into_iter().collect(),
            keyinput: 0x03FF & !1,
            control: 0x4003,
            watched: [Button::A, Button::B].into_iter().collect(),
            irq: true,
            all_watched: false,
            condition: true,
        }
    );
    hw.write16(KEYCNT_ADDR, 1 << 15 | WATCH_A_B, Access::NonSeq); // no IRQ, AND
    let state = hw.keypad_state();
    assert_eq!((state.irq, state.all_watched, state.condition), (false, true, false));
}

/// Each button has a distinct name, in `ALL`'s (bit) order.
#[test]
fn button_names_are_distinct() {
    let names: Vec<&str> = Button::ALL.iter().map(|button| button.name()).collect();
    assert_eq!(names, ["A", "B", "Select", "Start", "Right", "Left", "Up", "Down", "R", "L"]);
}

/// The canonical text form: `A+B` in bit order, `-` for none; parsing is its inverse, and an
/// unknown name is refused.
#[test]
fn keys_text_round_trips() {
    let held: Keys = [Button::Start, Button::A].into_iter().collect();
    assert_eq!(held.to_string(), "A+Start", "bit order, `+`-joined");
    assert_eq!(Keys::default().to_string(), "-");
    assert_eq!("A+Start".parse::<Keys>().unwrap(), held);
    assert_eq!("-".parse::<Keys>().unwrap(), Keys::default());
    assert_eq!("A+Zap".parse::<Keys>(), Err(KeysError::UnknownButton("Zap".to_string())));
}
