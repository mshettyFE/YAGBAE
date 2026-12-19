//! The GPIO port: 4 pins "contained in the ROM-chip", with three registers overlaid on ROM at
//! `C4`–`C9`. GBATEK "GBA Cart I/O Port (GPIO)". Only the RTC is behind it so far.
//!
//! Until the game makes the port readable, reads show the ROM ("or whatever non-zero data the
//! ROM holds"). Writes always reach it. It appears in every ROM window, being part of the ROM
//! chip (*verify*).

use super::super::unpredictable;
use super::rtc::{Pins, Rtc};

/// The registers' offsets in the ROM: data (bits 0–3, the pins), direction (per pin, 1 =
/// out), control (bit 0: readable).
const DATA: u32 = 0xC4;
const DIRECTION: u32 = 0xC6;
const CONTROL: u32 = 0xC8;
const END: u32 = CONTROL + 2;
const PINS: u8 = 0b1111;
const READABLE: u16 = 1;
/// The RTC's pins.
const SCK: u8 = 1 << 0;
const SIO: u8 = 1 << 1;
const CS: u8 = 1 << 2;

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Gpio {
    /// What the game last wrote to the data register.
    data: u8,
    direction: u8,
    readable: bool,
    rtc: Rtc,
}

impl Gpio {
    pub fn new(rtc: Rtc) -> Gpio {
        Gpio { data: 0, direction: 0, readable: false, rtc }
    }

    pub fn rtc(&self) -> &Rtc {
        &self.rtc
    }

    /// Whether `offset` in the ROM is one of the port's bytes.
    pub fn covers(offset: u32) -> bool {
        (DATA..END).contains(&offset)
    }

    /// The byte a read at `offset` shows, or `None` where the ROM shows: not the port's, or the
    /// port write-only.
    pub fn read_byte(&self, offset: u32) -> Option<u8> {
        if !self.readable || !Gpio::covers(offset) {
            return None;
        }
        Some(match offset {
            DATA => self.pins(),
            DIRECTION => self.direction,
            CONTROL => READABLE as u8,
            _ => 0, // the registers' high bytes
        })
    }

    /// A halfword write at `offset` (one of the port's) at `now`. Byte writes are ignored
    /// ("STRB opcodes are ignored", which GBATEK queries: "only in DS mode?"). Returns whether
    /// the RTC's settings changed.
    pub fn write(&mut self, offset: u32, value: u16, now: u64) -> bool {
        match offset {
            DATA => self.data = value as u8 & PINS,
            DIRECTION => self.direction = value as u8 & PINS,
            CONTROL => self.readable = value & READABLE != 0,
            _ => return false,
        }
        self.rtc.update(self.rtc_pins(), now)
    }

    /// A byte write to the port: ignored.
    pub fn write_byte(offset: u32) {
        unpredictable::gpio_byte_write(offset);
    }

    /// The pins as read: output pins as the game wrote them, input pins as the device drives
    /// them (SIO from the RTC; nothing else drives a pin: 0, *verify*).
    fn pins(&self) -> u8 {
        let device = if self.rtc.sio() { SIO } else { 0 };
        (self.data & self.direction) | (device & !self.direction & PINS)
    }

    /// The RTC's pins as the game drives them: SIO only while it's an output.
    fn rtc_pins(&self) -> Pins {
        let driven = |pin: u8| self.data & pin != 0;
        Pins { sck: driven(SCK), sio: (self.direction & SIO != 0).then(|| driven(SIO)), cs: driven(CS) }
    }
}

#[cfg(test)]
mod tests;
