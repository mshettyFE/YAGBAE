//! The registers: read-back, widths, byte writes, the copy into the internal registers on enable.

use super::*;
use Register::{Control, Count, Destination, Source};

/// IO offset of channel `n`'s `register`.
fn at(n: u32, register: Register) -> u32 {
    DMA_FIRST + CHANNEL_BYTES * n + register.offset()
}

/// Write a 32-bit register as the dispatch delivers it: two halfwords, low first.
fn write32(dma: &mut Dma, offset: u32, value: u32) {
    dma.write(offset, value as u16, ByteMask::Both);
    dma.write(offset + 2, (value >> 16) as u16, ByteMask::Both);
}

const IMMEDIATE: u16 = 0;
const VBLANK: u16 = 1 << 12;

const REGISTERS: [Register; 6] =
    [Source(Half::Low), Source(Half::High), Destination(Half::Low), Destination(Half::High), Count, Control];

/// `locate` and `offset` agree: every register of every channel maps back to itself.
#[test]
fn offsets_and_registers_round_trip() {
    for n in 0..CHANNELS as u32 {
        for register in REGISTERS {
            assert_eq!(locate(at(n, register)), (n as usize, register));
        }
    }
}

#[test]
fn the_offsets_cover_four_channels() {
    assert_eq!(at(3, Control) + 1, DMA_LAST);
    assert_eq!(locate(0x0BC), (1, Source(Half::Low)));
    assert_eq!(locate(0x0DE), (3, Control));
}

/// Only `CNT_H` reads back; bits 0–4 don't exist.
#[test]
fn only_control_reads_back() {
    let mut dma = Dma::default();
    write32(&mut dma, at(0, Source(Half::Low)), 0x0300_0000);
    write32(&mut dma, at(0, Destination(Half::Low)), 0x0200_0000);
    dma.write(at(0, Count), 4, ByteMask::Both);
    dma.write(at(0, Control), 0x7FFF, ByteMask::Both); // everything but enable
    let read = REGISTERS.map(|r| dma.read(at(0, r)));
    assert_eq!(read, [0, 0, 0, 0, 0, 0x77E0], "DMA0 has no DRQ bit");
    dma.write(at(3, Control), 0x7FFF, ByteMask::Both);
    assert_eq!(dma.read(at(3, Control)), 0x7FE0, "DMA3 does");
}

/// Addresses and counts are masked to each channel's width.
#[test]
fn widths_per_channel() {
    let mut dma = Dma::default();
    for n in 0..CHANNELS as u32 {
        write32(&mut dma, at(n, Source(Half::Low)), 0xFFFF_FFFF);
        write32(&mut dma, at(n, Destination(Half::Low)), 0xFFFF_FFFF);
        dma.write(at(n, Count), 0xFFFF, ByteMask::Both);
    }
    let written: Vec<(u32, u32, u16)> = dma.channels.iter().map(|c| (c.source, c.destination, c.count)).collect();
    assert_eq!(
        written,
        [
            (0x07FF_FFFF, 0x07FF_FFFF, 0x3FFF),
            (0x0FFF_FFFF, 0x07FF_FFFF, 0x3FFF),
            (0x0FFF_FFFF, 0x07FF_FFFF, 0x3FFF),
            (0x0FFF_FFFF, 0x0FFF_FFFF, 0xFFFF),
        ]
    );
}

/// A byte write changes only its byte, of whichever half of a word register.
#[test]
fn byte_writes_change_one_byte() {
    let mut dma = Dma::default();
    write32(&mut dma, at(1, Source(Half::Low)), 0x0123_4567);
    dma.write(at(1, Source(Half::High)), 0xAB00, ByteMask::High);
    dma.write(at(1, Source(Half::Low)), 0x00CD, ByteMask::Low);
    assert_eq!(dma.channels[1].source, 0x0B23_45CD, "then masked to 28 bits");
    dma.write(at(1, Control), 0x8000, ByteMask::High);
    dma.write(at(1, Control), 0x00FF, ByteMask::Low);
    assert_eq!(dma.read(at(1, Control)), 0x80E0);
}

/// Enabling copies the registers; later writes change only what the next enable copies.
#[test]
fn enabling_copies_the_registers() {
    let mut dma = Dma::default();
    write32(&mut dma, at(0, Source(Half::Low)), 0x0300_0000);
    write32(&mut dma, at(0, Destination(Half::Low)), 0x0200_0000);
    dma.write(at(0, Count), 4, ByteMask::Both);
    dma.write(at(0, Control), ENABLE.mask() | VBLANK, ByteMask::Both);
    let internal = Internal { source: 0x0300_0000, destination: 0x0200_0000, count: 4 };
    assert_eq!(dma.channels[0].internal, internal);

    write32(&mut dma, at(0, Source(Half::Low)), 0x0300_1000);
    dma.write(at(0, Count), 8, ByteMask::Both);
    dma.write(at(0, Control), ENABLE.mask() | VBLANK, ByteMask::Both); // still enabled: no new copy
    assert_eq!(dma.channels[0].internal, internal);

    dma.write(at(0, Control), 0, ByteMask::Both);
    dma.write(at(0, Control), ENABLE.mask() | VBLANK, ByteMask::Both);
    assert_eq!(dma.channels[0].internal, Internal { source: 0x0300_1000, destination: 0x0200_0000, count: 8 }, "re-enabled");
}

/// A count of 0 means the most the channel can do.
#[test]
fn a_zero_count_copies_as_the_maximum() {
    let mut dma = Dma::default();
    for n in 0..CHANNELS as u32 {
        dma.write(at(n, Control), ENABLE.mask() | VBLANK, ByteMask::Both);
    }
    let counts = dma.channels.map(|c| c.internal.count);
    assert_eq!(counts, [0x4000, 0x4000, 0x4000, 0x1_0000]);
}

/// Immediate channels want the bus once enabled; triggered ones wait; disabling stops either.
#[test]
fn immediate_channels_are_active_when_enabled() {
    let mut dma = Dma::default();
    dma.write(at(2, Control), ENABLE.mask() | VBLANK, ByteMask::Both);
    assert!(!dma.active(), "waits for VBlank");
    dma.write(at(1, Control), ENABLE.mask() | IMMEDIATE, ByteMask::Both);
    assert!(dma.active());
    dma.write(at(1, Control), 0, ByteMask::Both);
    assert!(!dma.active(), "disabled");
}
