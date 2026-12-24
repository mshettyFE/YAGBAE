//! The registers through the bus, with nothing attached: read-only bits per mode, the
//! transfers a lone console completes, and the interrupt.

use crate::bus::{Access, Bus};
use crate::hardware::Hardware;

const SIODATA32_L: u32 = 0x0400_0120;
const SIOMULTI: [u32; 4] = [0x0400_0120, 0x0400_0122, 0x0400_0124, 0x0400_0126];
const SIOCNT: u32 = 0x0400_0128;
const SIODATA8: u32 = 0x0400_012A;
const RCNT: u32 = 0x0400_0134;
const JOYCNT: u32 = 0x0400_0140;
const JOY_RECV: u32 = 0x0400_0150;
const JOY_TRANS: u32 = 0x0400_0154;
const JOYSTAT: u32 = 0x0400_0158;
const IF: u32 = 0x0400_0202;
const SERIAL_IRQ: u16 = 1 << 7;

/// `SIOCNT` bits: internal clock (0), start (7), 32-bit (12), multi-player (13), IRQ (14).
const INTERNAL: u16 = 1 << 0;
const START: u16 = 1 << 7;
const BITS_32: u16 = 1 << 12;
const MULTI: u16 = 1 << 13;
const UART: u16 = 3 << 12;
const IRQ: u16 = 1 << 14;

fn read16(hw: &mut Hardware, addr: u32) -> u16 {
    hw.read16(addr, Access::NonSeq).value
}

fn write16(hw: &mut Hardware, addr: u32, value: u16) {
    hw.write16(addr, value, Access::NonSeq);
}

fn serial_irq(hw: &mut Hardware) -> bool {
    read16(hw, IF) & SERIAL_IRQ != 0
}

/// Each mode's read-only `SIOCNT` bits, as a lone console has them; bit 15 always 0.
#[test]
fn siocnt_read_only_bits_by_mode() {
    let cases = [
        // normal: SI (2) high, 4–6 zero
        ("normal", 0xCF7B, 0x4F0F),
        // multi-player: parent (2: 0), bad connection (3: 0), ID 0 (4–5), no error (6)
        ("multi-player", 0xEF7F, 0x6F03),
        // UART: send not full (4: 0), receive empty (5: 1), no error (6: 0)
        ("UART", 0xFF7F, 0x7F2F),
    ];
    for (mode, written, read) in cases {
        let mut hw = Hardware::default();
        write16(&mut hw, SIOCNT, written);
        assert_eq!(read16(&mut hw, SIOCNT), read, "{mode}");
    }
}

/// Normal mode, internal clock: done at once, all 1s received, the interrupt if enabled.
#[test]
fn a_normal_transfer_with_the_internal_clock_completes() {
    let mut hw = Hardware::default();
    write16(&mut hw, SIODATA8, 0x1234);
    write16(&mut hw, SIOCNT, START | INTERNAL | IRQ);
    assert_eq!(read16(&mut hw, SIOCNT) & START, 0, "done");
    assert_eq!(read16(&mut hw, SIODATA8), 0x12FF, "8 bits of 1s received");
    assert!(serial_irq(&mut hw));

    let mut hw = Hardware::default();
    hw.write32(SIODATA32_L, 0x1234_5678, Access::NonSeq);
    write16(&mut hw, SIOCNT, START | INTERNAL | BITS_32);
    assert_eq!(hw.read32(SIODATA32_L, Access::NonSeq).value, 0xFFFF_FFFF, "32 bits of 1s");
    assert!(!serial_irq(&mut hw), "not enabled");
}

/// With an external clock, nothing clocks the transfer: busy for good.
#[test]
fn a_normal_transfer_with_an_external_clock_waits() {
    let mut hw = Hardware::default();
    write16(&mut hw, SIODATA8, 0x0012);
    write16(&mut hw, SIOCNT, START | IRQ);
    assert_eq!(read16(&mut hw, SIOCNT) & START, START, "still busy");
    assert_eq!(read16(&mut hw, SIODATA8), 0x0012);
    assert!(!serial_irq(&mut hw));
}

/// A lone parent's transfer: its own data in `SIOMULTI0`, `FFFF` for the missing children.
#[test]
fn a_multi_player_transfer_alone() {
    let mut hw = Hardware::default();
    write16(&mut hw, SIODATA8, 0x5A5A); // SIOMLT_SEND
    write16(&mut hw, SIOCNT, MULTI | START | IRQ);
    let multi = SIOMULTI.map(|addr| read16(&mut hw, addr));
    assert_eq!(multi, [0x5A5A, 0xFFFF, 0xFFFF, 0xFFFF]);
    assert_eq!(read16(&mut hw, SIOCNT) & START, 0);
    assert!(serial_irq(&mut hw));
}

/// UART's bit 7 is the data length, not a start bit: nothing happens.
#[test]
fn uart_bit_7_starts_nothing() {
    let mut hw = Hardware::default();
    write16(&mut hw, SIODATA8, 0x0012);
    write16(&mut hw, SIOCNT, UART | START | IRQ);
    assert_eq!((read16(&mut hw, SIOCNT) & START, read16(&mut hw, SIODATA8)), (START, 0x0012));
    assert!(!serial_irq(&mut hw));
}

/// `RCNT`: bits 9–13 read 0. In general-purpose mode (bits 14–15: `10`), input pins read high.
#[test]
fn rcnt() {
    let mut hw = Hardware::default();
    write16(&mut hw, RCNT, 0x3E00);
    assert_eq!(read16(&mut hw, RCNT), 0x0000, "bits 9–13 read-only");
    // SC and SI out (directions 4 and 6), driven low; SD and SO in.
    write16(&mut hw, RCNT, 0x8050);
    assert_eq!(read16(&mut hw, RCNT), 0x805A, "SD and SO pulled high");
}

/// JOY bus: `JOYCNT`'s flags are never set (no commands come), bit 6 is read/write; writing
/// `JOY_TRANS` sets `JOYSTAT` bit 1; `JOYSTAT` bits 4–5 are read/write, the rest read-only.
#[test]
fn joy_bus_registers() {
    let mut hw = Hardware::default();
    write16(&mut hw, JOYCNT, 0xFFFF);
    assert_eq!(read16(&mut hw, JOYCNT), 0x0040);
    write16(&mut hw, JOYSTAT, 0xFFFF);
    assert_eq!(read16(&mut hw, JOYSTAT), 0x0030);
    write16(&mut hw, JOY_RECV, 0x1234);
    assert_eq!(read16(&mut hw, JOYSTAT), 0x0030, "JOY_RECV isn't JOY_TRANS");
    write16(&mut hw, JOY_TRANS + 2, 0xBEEF);
    assert_eq!((read16(&mut hw, JOY_TRANS + 2), read16(&mut hw, JOYSTAT)), (0xBEEF, 0x0032));
}

/// The BIOS leaves `RCNT` at `8000h` (general-purpose mode, every pin an input): read as all
/// pins high.
#[test]
fn after_the_bios_every_pin_reads_high() {
    let mut hw = Hardware::default();
    hw.skip_bios();
    assert_eq!(read16(&mut hw, RCNT), 0x800F);
}
