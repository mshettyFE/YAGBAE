//! Reading and writing fields, at both register widths, and the width check.

use super::*;

/// A named field reads, and puts back, the same bits as `bits` / `bit`.
#[test]
fn fields() {
    const START_TIMING: Field = Field::new(12, 2);
    assert_eq!(START_TIMING.get(0xA000), bits(0xA000, 13, 12));
    assert_eq!(START_TIMING.get(0x3000), 3);
    assert_eq!(START_TIMING.put(2), 0x2000);
    assert!(Field::<u32>::bit(15).flag(0x8000));
    assert_eq!(Field::<u32>::bit(15).put_flag(true), 0x8000);
}

/// A field of a 16-bit register reads and writes `u16`s; its top bit is bit 15.
#[test]
fn fields_of_halfword_registers() {
    const ENABLE: Field<u16> = Field::bit(15);
    const START_TIMING: Field<u16> = Field::new(12, 2);
    let control: u16 = 0xB000;
    assert!(ENABLE.flag(control));
    assert_eq!(START_TIMING.get(control), 3);
    assert_eq!(START_TIMING.put(2) | ENABLE.put_flag(true), 0xA000);
}

/// A field has to fit its register.
#[test]
#[should_panic(expected = "the field doesn't fit its register")]
fn a_field_past_its_register_is_rejected() {
    Field::<u16>::new(14, 4);
}

/// Masks come out in the register's own type, and combine in `const`s.
#[test]
fn masks_are_typed_and_const() {
    const LOW: Field<u16> = Field::new(0, 4);
    const TOP: Field<u16> = Field::bit(15);
    const BOTH: u16 = LOW.mask() | TOP.mask();
    assert_eq!(BOTH, 0x800F);
    assert_eq!(!TOP.mask(), 0x7FFF, "inverted within 16 bits, not 32");
    assert_eq!(Field::<u32>::new(0, 32).mask(), u32::MAX);
}

/// `set` replaces the field's bits, clearing as well as setting, and leaves the rest alone;
/// OR-ing `put` into the register would leave old bits behind.
#[test]
fn set_replaces_only_the_field() {
    const ENABLE: Field<u16> = Field::bit(15);
    const START_TIMING: Field<u16> = Field::new(12, 2);
    let mut control: u16 = 0xBA40; // enabled, start timing 3, other bits set
    START_TIMING.set(&mut control, 1);
    assert_eq!(control, 0x9A40, "0b11 replaced by 0b01, not OR-ed into it");
    ENABLE.set_flag(&mut control, false);
    assert_eq!(control, 0x1A40, "only bit 15 cleared");
    ENABLE.set_flag(&mut control, true);
    assert_eq!(control, 0x9A40);
    assert_eq!(0xBA40 | START_TIMING.put(1), 0xBA40, "what OR-ing would have done: nothing");
}
