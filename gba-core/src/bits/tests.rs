use super::*;

#[test]
fn merges_only_the_selected_bits() {
    assert_eq!(merge_bits(0x1234u16, 0xABCD, 0x00FF), 0x12CD);
    assert_eq!(merge_bits(0x1234_5678u32, 0xABCD_EF01, 0xFF00_00F0), 0xAB34_5608);
    assert_eq!(merge_bits(0x1234u16, 0xABCD, 0), 0x1234, "no bits: unchanged");
    assert_eq!(merge_bits(0x1234u16, 0xABCD, 0xFFFF), 0xABCD, "all bits: the new value");
}

#[test]
fn bit_and_bits() {
    assert!(bit(0b1000, 3));
    assert!(!bit(0b1000, 2));
    assert!(bit(0x8000_0000, 31));
    assert_eq!(bits(0b1101_0000, 7, 4), 0b1101);
    assert_eq!(bits(0xDEAD_BEEF, 31, 0), 0xDEAD_BEEF);
    assert_eq!(bits(0xDEAD_BEEF, 31, 28), 0xD);
    assert_eq!(bits(0xDEAD_BEEF, 0, 0), 1);
}

#[test]
fn sign_extension() {
    assert_eq!(sign_extend(0x00_0001, 24), 1);
    assert_eq!(sign_extend(0xFF_FFFF, 24), -1);
    assert_eq!(sign_extend(0x80_0000, 24), -0x80_0000);
    assert_eq!(sign_extend(0b0111, 4), 7);
    assert_eq!(sign_extend(0b1000, 4), -8);
    assert_eq!(sign_extend(0xFFFF_FFFF, 32), -1);
}

/// A named field reads, and puts back, the same bits as `bits` / `bit`.
#[test]
fn fields() {
    const START_TIMING: Field = Field::new(12, 2);
    assert_eq!(START_TIMING.get(0xA000), bits(0xA000, 13, 12));
    assert_eq!(START_TIMING.get(0x3000), 3);
    assert_eq!(START_TIMING.put(2), 0x2000);
    assert!(Field::bit(15).flag(0x8000));
    assert_eq!(Field::bit(15).put_flag(true), 0x8000);
}

#[test]
fn repeats_narrow_values() {
    assert_eq!(repeat_byte(0xAB), 0xABAB_ABAB);
    assert_eq!(repeat_byte(0xAB) as u16, 0xABAB, "truncated: a halfword's worth");
    assert_eq!(repeat_half(0x1234), 0x1234_1234);
}

/// Each width takes the lane its address selects; narrower reads ignore the bits below their
/// alignment.
#[test]
fn lanes_by_address_and_width() {
    let value: u32 = 0x1234_5678;
    assert_eq!([0, 1, 2, 3].map(|a| lane::<u8, _>(value, a)), [0x78, 0x56, 0x34, 0x12]);
    assert_eq!([0, 1, 2, 3].map(|a| lane::<u16, _>(value, a)), [0x5678, 0x5678, 0x1234, 0x1234]);
    assert_eq!(lane::<u32, _>(value, 3), value);
}

/// A narrower value masks the address itself: the full address is passed, and only the bits
/// inside the value count.
#[test]
fn lanes_of_narrower_values() {
    let half: u16 = 0xABCD;
    assert_eq!([0, 1, 2, 3].map(|a| lane::<u8, _>(half, a)), [0xCD, 0xAB, 0xCD, 0xAB]);
    assert_eq!(lane::<u16, _>(half, 3), half);
    assert_eq!(lane::<u8, _>(0x42u8, 3), 0x42);
}

#[test]
#[should_panic(expected = "a Half lane of a Byte")]
#[cfg(debug_assertions)]
fn a_lane_wider_than_its_value_is_a_bug() {
    let _: u16 = lane(0x42u8, 0);
}

#[test]
fn aligns_down_to_the_size() {
    assert_eq!([Size::Byte, Size::Half, Size::Word].map(|s| align(0x0300_0007, s)), [0x0300_0007, 0x0300_0006, 0x0300_0004]);
    assert_eq!(align(0x0300_0004, Size::Word), 0x0300_0004, "already aligned");
}

#[test]
fn one_positions_lowest_first() {
    assert_eq!(one_positions(0b1010_0001).collect::<Vec<_>>(), [0, 5, 7]);
    assert_eq!(one_positions(0).count(), 0);
    assert_eq!(one_positions(0x8000_0001).collect::<Vec<_>>(), [0, 31]);
    assert_eq!(one_positions(u32::MAX).collect::<Vec<_>>(), (0..32).collect::<Vec<_>>());
}
