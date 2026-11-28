use super::*;

#[test]
fn merges_only_the_selected_bits() {
    assert_eq!(merge_bits(0x1234u16, 0xABCD, 0x00FF), 0x12CD);
    assert_eq!(merge_bits(0x1234_5678u32, 0xABCD_EF01, 0xFF00_00F0), 0xAB34_5608);
    assert_eq!(merge_bits(0x1234u16, 0xABCD, 0), 0x1234, "no bits: unchanged");
    assert_eq!(merge_bits(0x1234u16, 0xABCD, 0xFFFF), 0xABCD, "all bits: the new value");
}
