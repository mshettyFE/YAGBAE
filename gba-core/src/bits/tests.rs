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
