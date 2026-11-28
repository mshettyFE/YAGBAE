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
