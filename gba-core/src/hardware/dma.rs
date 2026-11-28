//! DMA: four channels that copy memory without the CPU. See `design/dma.md`.
//!
//! The device holds the registers and decides what to transfer; `Hardware` moves the data
//! through its own access path. Values from GBATEK ("DMA Transfers").
//!
//! Each channel has registers: `SAD` (source, word), `DAD`
//! (destination, word), `CNT_L` (unit count, half) and `CNT_H` (control, half). Only `CNT_H`
//! reads back.

use super::io::ByteMask;
use crate::field::Field;

/// The number of DMA channels, DMA0 (highest priority) to DMA3.
pub const CHANNELS: usize = 4;

/// The IO offsets of the DMA registers: DMA0 `SAD` to DMA3 `CNT_H`.
pub const DMA_FIRST: u32 = 0x0B0;
pub const DMA_LAST: u32 = 0x0DF;
const CHANNEL_BYTES: u32 = 12;
// The block is exactly the channels' registers, back to back.
const _: () = assert!(DMA_FIRST + CHANNELS as u32 * CHANNEL_BYTES - 1 == DMA_LAST);

/// Which half of a 32-bit register a halfword access reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Half {
    Low,
    High,
}

/// A channel's registers, in halfwords as the dispatch delivers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Register {
    /// `SAD`.
    Source(Half),
    /// `DAD`.
    Destination(Half),
    /// `CNT_L`.
    Count,
    /// `CNT_H`.
    Control,
}

#[cfg(test)]
impl Register {
    /// The register's offset within its channel's 12 bytes: `locate`'s inverse, for tests.
    const fn offset(self) -> u32 {
        match self {
            Register::Source(Half::Low) => 0x0,
            Register::Source(Half::High) => 0x2,
            Register::Destination(Half::Low) => 0x4,
            Register::Destination(Half::High) => 0x6,
            Register::Count => 0x8,
            Register::Control => 0xA,
        }
    }
}

/// `CNT_H`'s fields (bits 0–4 don't exist).
/// how the destination address steps (increment, decrement, fixed, increment and reload).
const DESTINATION_CONTROL: Field<u16> = Field::new(5, 2);
/// how the source address steps (increment, decrement, fixed, prohibited).
const SOURCE_CONTROL: Field<u16> = Field::new(7, 2);
const REPEAT: Field<u16> = Field::bit(9);
/// 0 halfword units, 1 word units.
const WORD_UNITS: Field<u16> = Field::bit(10);
/// Game Pak DRQ, DMA3 only.
const DRQ: Field<u16> = Field::bit(11);
/// when the channel starts (`StartTiming`).
const START_TIMING: Field<u16> = Field::new(12, 2);
const IRQ_AT_END: Field<u16> = Field::bit(14);
const ENABLE: Field<u16> = Field::bit(15);
/// The bits that exist: 5–15. Bit 11 (Game Pak DRQ) only on DMA3 
/// need to verify that DMA0–2 read it back as 0). Little endian
const CONTROL_BITS: u16 = DESTINATION_CONTROL.mask()
    | SOURCE_CONTROL.mask()
    | REPEAT.mask()
    | WORD_UNITS.mask()
    | DRQ.mask()
    | START_TIMING.mask()
    | IRQ_AT_END.mask()
    | ENABLE.mask();
const _: () = assert!(CONTROL_BITS == 0xFFE0);

/// When a channel starts, from `CNT_H` bits 12–13.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartTiming {
    Immediate,
    VBlank,
    HBlank,
    /// Sound FIFO (DMA1/2) or video capture (DMA3). Not implemented yet.
    Special,
}

/// The internal registers (GBATEK's term): the addresses and count a running transfer works on,
/// copied from the written registers when the channel is enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Internal {
    source: u32,
    destination: u32,
    /// Units left. A written count of 0 is copied as the channel's maximum.
    count: u32,
}

/// The per-channel differences: how many address bits and count bits it has, as the fields of
/// `SAD`, `DAD` and `CNT_L` that exist (higher bits are ignored).
struct Widths {
    source: Field,
    destination: Field,
    count: Field<u16>,
}

/// An address reaching internal memory only (up to `0x07FF_FFFF`).
const INTERNAL_ADDRESS: Field = Field::new(0, 27);
/// An address reaching any memory, the cartridge included (up to `0x0FFF_FFFF`).
const ANY_ADDRESS: Field = Field::new(0, 28);
const SHORT_COUNT: Field<u16> = Field::new(0, 14);
const LONG_COUNT: Field<u16> = Field::new(0, 16);

/// DMA0 reaches internal memory only; only DMA3 can write the cartridge, and only DMA3 has a
/// 16-bit count.
const WIDTHS: [Widths; CHANNELS] = [
    Widths { source: INTERNAL_ADDRESS, destination: INTERNAL_ADDRESS, count: SHORT_COUNT },
    Widths { source: ANY_ADDRESS, destination: INTERNAL_ADDRESS, count: SHORT_COUNT },
    Widths { source: ANY_ADDRESS, destination: INTERNAL_ADDRESS, count: SHORT_COUNT },
    Widths { source: ANY_ADDRESS, destination: ANY_ADDRESS, count: LONG_COUNT },
];


#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Channel {
    /// As last written (`SAD`, `DAD`, `CNT_L` are write-only), masked to the channel's width.
    source: u32,
    destination: u32,
    count: u16,
    /// `CNT_H`, with the enable bit.
    control: u16,
    internal: Internal,
    /// Started and not yet finished: the channel wants the bus. Immediate channels are active
    /// as soon as they're enabled; the others once triggered.
    active: bool,
}

impl Channel {
    /// When the channel starts, from `CNT_H` bits 12–13 (GBATEK's "DMA Start Timing").
    fn start_timing(&self) -> StartTiming {
        match START_TIMING.get(self.control) {
            0 => StartTiming::Immediate,
            1 => StartTiming::VBlank,
            2 => StartTiming::HBlank,
            _ => StartTiming::Special,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dma {
    channels: [Channel; CHANNELS],
}



/// The channel and register a DMA IO offset (halfword-aligned, as the dispatch delivers) names.
fn locate(offset: u32) -> (usize, Register) {
    debug_assert!((DMA_FIRST..=DMA_LAST).contains(&offset), "no DMA register at IO offset {offset:#x}");
    let relative = offset - DMA_FIRST;
    let register = match relative % CHANNEL_BYTES {
        0x0 => Register::Source(Half::Low),
        0x2 => Register::Source(Half::High),
        0x4 => Register::Destination(Half::Low),
        0x6 => Register::Destination(Half::High),
        0x8 => Register::Count,
        0xA => Register::Control,
        _ => unreachable!("no DMA register at IO offset {offset:#x} (not halfword-aligned)"),
    };
    ((relative / CHANNEL_BYTES) as usize, register)
}

impl Half {
    /// This half of a 32-bit register.
    const fn field(self) -> Field {
        match self {
            Half::Low => Field::new(0, 16),
            Half::High => Field::new(16, 16),
        }
    }
}

/// A 32-bit register with one `half` written with `value` under `mask`: that half read out,
/// the byte-masked write merged into it, and put back.
fn merge_half(old: u32, half: Half, value: u16, mask: ByteMask) -> u32 {
    let field = half.field();
    let mut register = old;
    field.set(&mut register, mask.merge(field.get(old) as u16, value) as u32);
    register
}

impl Dma {
    /// Read the register at IO `offset`. Only `CNT_H` reads back; the write-only registers
    /// read 0 for now.
    pub fn read(&self, offset: u32) -> u16 {
        let (n, register) = locate(offset);
        match register {
            Register::Control => self.channels[n].control,
            Register::Source(_) | Register::Destination(_) | Register::Count => 0,
        }
    }

    /// Write the register at IO `offset`.
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask) {
        let (n, register) = locate(offset);
        let widths = &WIDTHS[n];
        let channel = &mut self.channels[n];
        match register {
            Register::Source(half) => channel.source = merge_half(channel.source, half, value, mask) & widths.source.mask(),
            Register::Destination(half) => channel.destination = merge_half(channel.destination, half, value, mask) & widths.destination.mask(),
            Register::Count => channel.count = mask.merge_writable(channel.count, value, widths.count.mask()),
            Register::Control => {
                let bits = if n == 3 { CONTROL_BITS } else { CONTROL_BITS & !DRQ.mask() };
                // Enabling a channel (the enable bit going 0 -> 1)
                // copies its registers into the internal ones; disabling it stops it.
                let was_enabled = ENABLE.flag(channel.control);
                channel.control = mask.merge_writable(channel.control, value, bits);
                match (was_enabled, ENABLE.flag(channel.control)) {
                    (false, true) => {
                        let count = match channel.count {
                            0 => widths.count.mask() as u32 + 1,
                            count => count as u32,
                        };
                        channel.internal = Internal { source: channel.source, destination: channel.destination, count };
                        channel.active = channel.start_timing() == StartTiming::Immediate;
                    }
                    (true, false) => channel.active = false,
                    _ => {}
                }
            }
        }
    }

    /// Whether any channel wants the bus.
    pub fn active(&self) -> bool {
        self.channels.iter().any(|c| c.active)
    }
}

#[cfg(test)]
mod tests;
