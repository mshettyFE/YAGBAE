//! The compact text form.

use super::*;

#[test]
fn shows_set_bits_in_uppercase_then_the_mode() {
    let psr = |bits| Psr::try_from_bits(bits).expect("valid mode bits").to_string();
    assert_eq!(psr(0x0000_001F), "nzcv ift sys", "nothing set");
    assert_eq!(psr(0x6000_0093), "nZCv Ift svc", "Z, C, IRQs masked");
    assert_eq!(psr(0xF000_00F2), "NZCV IFT irq", "everything set");
    assert_eq!(psr(0x0000_0030), "nzcv ifT usr", "THUMB");
}
