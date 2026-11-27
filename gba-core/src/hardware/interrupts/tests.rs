//! Requests, the IRQ line, and register reads/writes with byte masks.

use super::*;
use crate::hardware::io::ByteMask;

/// The bit numbers match GBATEK's table.
#[test]
fn each_source_has_its_bit() {
    let bits: Vec<u32> = Irq::ALL.iter().map(|irq| irq.bit().trailing_zeros()).collect();
    assert_eq!(bits, (0..14).collect::<Vec<_>>());
    assert_eq!(Irq::Dma0.bit(), 1 << 8);
    assert_eq!(Irq::GamePak.bit(), 1 << 13);
}

#[test]
fn request_sets_only_its_bit() {
    for irq in Irq::ALL {
        let mut interrupts = Interrupts::default();
        interrupts.request(irq);
        assert_eq!(interrupts.read(IF), irq.bit(), "{irq:?}");
    }
}

#[test]
fn repeated_requests_collapse() {
    let mut interrupts = Interrupts::default();
    interrupts.request(Irq::HBlank);
    interrupts.request(Irq::HBlank);
    assert_eq!(interrupts.read(IF), Irq::HBlank.bit());
    interrupts.write(IF, Irq::HBlank.bit(), ByteMask::Both);
    assert_eq!(interrupts.read(IF), 0, "one acknowledge clears it");
}

/// Every source, with IME, its IE bit and its IF bit each on or off: the line is high only
/// when all three are on; `pending` ignores IME.
#[test]
fn line_needs_master_enable_and_request() {
    for irq in Irq::ALL {
        for master in [false, true] {
            for enabled in [false, true] {
                for requested in [false, true] {
                    let mut interrupts = Interrupts::default();
                    interrupts.write(IME, master as u16, ByteMask::Both);
                    // Enable every *other* source too, so only this source's bit decides.
                    let others = !irq.bit() & 0x3FFF;
                    interrupts.write(IE, if enabled { irq.bit() } else { others }, ByteMask::Both);
                    if requested {
                        interrupts.request(irq);
                    }
                    let case = format!("{irq:?} IME={master} IE={enabled} IF={requested}");
                    assert_eq!(interrupts.pending(), enabled && requested, "pending, {case}");
                    assert_eq!(interrupts.irq_line(), master && enabled && requested, "line, {case}");
                }
            }
        }
    }
}

#[test]
fn acknowledging_clears_only_bits_written_as_1() {
    let mut interrupts = Interrupts::default();
    for irq in [Irq::VBlank, Irq::HBlank, Irq::Dma0, Irq::Keypad] {
        interrupts.request(irq);
    }
    interrupts.write(IF, Irq::HBlank.bit(), ByteMask::Both);
    assert_eq!(interrupts.read(IF), Irq::VBlank.bit() | Irq::Dma0.bit() | Irq::Keypad.bit());
    interrupts.write(IF, 0, ByteMask::Both);
    assert_eq!(interrupts.read(IF), Irq::VBlank.bit() | Irq::Dma0.bit() | Irq::Keypad.bit(), "writing 0 does nothing");
}

/// A byte write to IF acknowledges within that byte only, even if the value's other byte is
/// all ones.
#[test]
fn byte_acknowledge_leaves_the_other_byte_alone() {
    let mut interrupts = Interrupts::default();
    interrupts.request(Irq::VBlank); // low byte
    interrupts.request(Irq::Dma0); // high byte
    interrupts.write(IF, 0xFFFF, ByteMask::Low);
    assert_eq!(interrupts.read(IF), Irq::Dma0.bit());
    interrupts.write(IF, 0xFFFF, ByteMask::High);
    assert_eq!(interrupts.read(IF), 0);
}

#[test]
fn enable_byte_writes_merge() {
    let mut interrupts = Interrupts::default();
    interrupts.write(IE, 0x1234, ByteMask::Both);
    interrupts.write(IE, 0xFFAB, ByteMask::Low);
    assert_eq!(interrupts.read(IE), 0x12AB);
    interrupts.write(IE, 0xCDFF, ByteMask::High);
    assert_eq!(interrupts.read(IE), 0xCDAB);
}

#[test]
fn master_enable_is_bit_0_only() {
    let mut interrupts = Interrupts::default();
    interrupts.write(IME, 0xFFFE, ByteMask::Both);
    assert_eq!(interrupts.read(IME), 0, "bit 0 clear: off, other bits ignored");
    interrupts.write(IME, 0x0001, ByteMask::Both);
    assert_eq!(interrupts.read(IME), 1);
    interrupts.write(IME, 0x0000, ByteMask::High);
    assert_eq!(interrupts.read(IME), 1, "a high-byte write doesn't touch bit 0");
}

#[test]
fn starts_with_everything_off() {
    let interrupts = Interrupts::default();
    assert_eq!([interrupts.read(IE), interrupts.read(IF), interrupts.read(IME)], [0, 0, 0]);
    assert!(!interrupts.irq_line());
}
