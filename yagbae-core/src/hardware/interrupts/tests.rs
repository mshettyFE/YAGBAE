//! Requests, the IRQ line, and register reads/writes with byte masks.

use super::*;
use crate::hardware::io::ByteMask;

/// The bit numbers match GBATEK's table.
#[test]
fn each_source_has_its_bit() {
    let bits: Vec<u32> = Interrupt::ALL.iter().map(|irq| irq.bit().trailing_zeros()).collect();
    assert_eq!(bits, (0..14).collect::<Vec<_>>());
    assert_eq!(Interrupt::Dma0.bit(), 1 << 8);
    assert_eq!(Interrupt::GamePak.bit(), 1 << 13);
}

#[test]
fn request_sets_only_its_bit() {
    for irq in Interrupt::ALL {
        let mut interrupts = Interrupts::default();
        interrupts.request(irq);
        assert_eq!(interrupts.read(IF), irq.bit(), "{irq:?}");
    }
}

#[test]
fn repeated_requests_collapse() {
    let mut interrupts = Interrupts::default();
    interrupts.request(Interrupt::HBlank);
    interrupts.request(Interrupt::HBlank);
    assert_eq!(interrupts.read(IF), Interrupt::HBlank.bit());
    interrupts.write(IF, Interrupt::HBlank.bit(), ByteMask::Both);
    assert_eq!(interrupts.read(IF), 0, "one acknowledge clears it");
}

/// Every source, with IME, its IE bit and its IF bit each on or off: the line is high only
/// when all three are on; `pending` ignores IME.
#[test]
fn line_needs_master_enable_and_request() {
    for irq in Interrupt::ALL {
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
    for irq in [Interrupt::VBlank, Interrupt::HBlank, Interrupt::Dma0, Interrupt::Keypad] {
        interrupts.request(irq);
    }
    interrupts.write(IF, Interrupt::HBlank.bit(), ByteMask::Both);
    assert_eq!(interrupts.read(IF), Interrupt::VBlank.bit() | Interrupt::Dma0.bit() | Interrupt::Keypad.bit());
    interrupts.write(IF, 0, ByteMask::Both);
    assert_eq!(interrupts.read(IF), Interrupt::VBlank.bit() | Interrupt::Dma0.bit() | Interrupt::Keypad.bit(), "writing 0 does nothing");
}

/// A byte write to IF acknowledges within that byte only, even if the value's other byte is
/// all ones.
#[test]
fn byte_acknowledge_leaves_the_other_byte_alone() {
    let mut interrupts = Interrupts::default();
    interrupts.request(Interrupt::VBlank); // low byte
    interrupts.request(Interrupt::Dma0); // high byte
    interrupts.write(IF, 0xFFFF, ByteMask::Low);
    assert_eq!(interrupts.read(IF), Interrupt::Dma0.bit());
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

/// The snapshot: raw registers, and only the sources both requested and enabled as pending.
#[test]
fn state_snapshot() {
    let mut interrupts = Interrupts::default();
    interrupts.write(IE, Interrupt::VBlank.bit() | Interrupt::Dma0.bit() | Interrupt::Keypad.bit(), ByteMask::Both);
    interrupts.write(IME, 1, ByteMask::Both);
    interrupts.request(Interrupt::HBlank); // requested, not enabled
    interrupts.request(Interrupt::Keypad);
    interrupts.request(Interrupt::VBlank);
    let s = interrupts.state();
    assert_eq!((s.enable, s.requested, s.master_enable), (0x1101, 0x1003, true));
    assert_eq!(s.pending, [Interrupt::VBlank, Interrupt::Keypad], "in bit order");
}

/// A set lists its sources in bit order, skipping the bits no source has (14–15), and keeps
/// those bits through `bits` all the same.
#[test]
fn a_set_iterates_its_sources_and_keeps_raw_bits() {
    let set = InterruptSet::from_bits(Interrupt::Dma0.bit() | Interrupt::VBlank.bit() | 0xC000);
    assert_eq!(set.iter().collect::<Vec<_>>(), [Interrupt::VBlank, Interrupt::Dma0]);
    assert_eq!(set.bits(), 0xC101, "bits 14–15 kept");
    assert!(set.contains(Interrupt::Dma0) && !set.contains(Interrupt::HBlank));
    assert!(InterruptSet::default().is_empty());
}

/// Acknowledging removes exactly the sources written; inserting is idempotent.
#[test]
fn a_set_inserts_and_removes() {
    let mut set = InterruptSet::default();
    set.insert(Interrupt::HBlank);
    set.insert(Interrupt::HBlank);
    set.insert(Interrupt::Timer2);
    set.remove_all(InterruptSet::from_bits(Interrupt::HBlank.bit() | Interrupt::Keypad.bit()));
    assert_eq!(set.iter().collect::<Vec<_>>(), [Interrupt::Timer2]);
    let enabled = InterruptSet::from_bits(Interrupt::Timer2.bit() | Interrupt::Serial.bit());
    assert_eq!(set.intersection(enabled).iter().collect::<Vec<_>>(), [Interrupt::Timer2]);
}
