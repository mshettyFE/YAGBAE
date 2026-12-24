//! Serial communication, with nothing attached: no link cable, no other GBA, no JOY bus
//! device. A stub: the registers read and write as GBATEK lays them out ("GBA Communication
//! Ports"), and what a lone console can do on its own happens. Nothing ever arrives.
//!
//! - Normal mode with the internal clock completes a transfer, receiving all 1s ("SI State ...
//!   1=High/None", *verify*). With an external clock nothing clocks it: it stays busy.
//! - Multi-player: a parent with a bad connection (nothing on SD). A started transfer ends as
//!   GBATEK says a lone parent's does, by timeout: `SIOMULTI0` its own data, the rest `FFFF`.
//! - Transfers complete at once, not after their bit times (a stub; *verify* if a game cares).
//!   The serial interrupt is requested at completion if enabled.
//! - UART: send never full, receive always empty. General-purpose: input pins read high (the
//!   internal pull-ups), so SI never falls and its interrupt never comes. JOY bus: no commands.

use super::interrupts::{Interrupt, Interrupts};
use super::io::ByteMask;
use crate::field::Field;

/// The registers' IO offsets. `0x120`–`0x126`: `SIODATA32` (normal 32-bit), or `SIOMULTI0`–`3`
/// (multi-player); `0x128`: `SIOCNT`; `0x12A`: `SIODATA8` (normal 8-bit, UART), or
/// `SIOMLT_SEND` (multi-player).
pub const SIO_FIRST: u32 = 0x120;
pub const SIO_LAST: u32 = 0x12A;
const SIOCNT: u32 = 0x128;
const SIODATA8: u32 = 0x12A;
pub const RCNT: u32 = 0x134;
pub const JOYCNT: u32 = 0x140;
/// `JOY_RECV` (`0x150`, 32 bits), `JOY_TRANS` (`0x154`, 32 bits), `JOYSTAT` (`0x158`).
pub const JOY_FIRST: u32 = 0x150;
pub const JOY_LAST: u32 = 0x158;
const JOY_TRANS: u32 = 0x154;
const JOYSTAT: u32 = 0x158;
const HALFWORD: u32 = 2;

/// The mode: `RCNT` bits 14–15, then `SIOCNT` bits 12–13.
const RCNT_MODE: Field<u16> = Field::new(14, 2);
const SIOCNT_MODE: Field<u16> = Field::new(12, 2);

/// `SIOCNT`, normal mode.
const INTERNAL_CLOCK: Field<u16> = Field::bit(0);
const START: Field<u16> = Field::bit(7);
const IRQ_ENABLE: Field<u16> = Field::bit(14);
/// Read-only in every mode: "Not used, Read only, always 0".
const SIOCNT_WRITABLE: u16 = 0x7FFF;
/// Normal mode's read-only bits: SI (bit 2, "1=High/None": nothing drives it) and 4–6 ("always
/// 0 ?").
const NORMAL_READ_ONLY: u16 = 0b0111_0100;
const SI_HIGH: u16 = 1 << 2;
/// Multi-player's: SI-terminal (2: 0, parent), SD-terminal (3: 0, bad connection), the ID (4–5:
/// 0, parent), error (6: 0).
const MULTI_READ_ONLY: u16 = 0b0111_1100;
/// UART's: send full (4: 0), receive empty (5: 1), error (6: 0).
const UART_READ_ONLY: u16 = 0b0111_0000;
const RECEIVE_EMPTY: u16 = 1 << 5;
/// What a transfer receives from nobody, and what `SIOMULTI1`–`3` hold without children.
const NOTHING: u16 = 0xFFFF;
const NOTHING_8: u16 = 0x00FF;

/// `RCNT`: bits 9–13 "Always 0, read only". In general-purpose mode, bits 0–3 are the pins'
/// data, bits 4–7 their directions (1 = out).
const RCNT_WRITABLE: u16 = 0b1100_0001_1111_1111;
const PIN_DATA: Field<u16> = Field::new(0, 4);
const PIN_DIRECTION: Field<u16> = Field::new(4, 4);

/// `JOYCNT`: bits 0–2 are flags a write of 1 acknowledges (never set: no commands come); bit 6
/// enables the reset command's interrupt.
const JOYCNT_WRITABLE: u16 = 1 << 6;
/// `JOYSTAT`: bit 1 set by writing `JOY_TRANS` ("automatically set"), bit 3 by the remote side
/// (never); bits 4–5 general purpose.
const JOYSTAT_WRITABLE: u16 = 0b11_0000;
const JOYSTAT_TRANS_WRITTEN: u16 = 1 << 1;

/// The mode the registers select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Normal8,
    Normal32,
    MultiPlayer,
    Uart,
    GeneralPurpose,
    JoyBus,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Serial {
    /// `0x120`–`0x126`.
    data: [u16; 4],
    /// `SIOCNT`, its writable bits.
    control: u16,
    /// `SIODATA8` / `SIOMLT_SEND`.
    send: u16,
    rcnt: u16,
    joycnt: u16,
    /// `JOY_RECV` and `JOY_TRANS`, low halves first.
    joy: [u16; 4],
    joystat: u16,
}

impl Serial {
    /// The register at `offset`. Pure.
    pub fn read(&self, offset: u32) -> u16 {
        match offset {
            SIO_FIRST..SIOCNT => self.data[((offset - SIO_FIRST) / HALFWORD) as usize],
            SIOCNT => self.siocnt(),
            SIODATA8 => self.send,
            RCNT => self.rcnt(),
            JOYCNT => self.joycnt,
            JOY_FIRST..JOYSTAT => self.joy[((offset - JOY_FIRST) / HALFWORD) as usize],
            JOYSTAT => self.joystat,
            _ => unreachable!("no serial register at IO offset {offset:#x}"),
        }
    }

    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, interrupts: &mut Interrupts) {
        match offset {
            SIO_FIRST..SIOCNT => {
                let at = ((offset - SIO_FIRST) / HALFWORD) as usize;
                self.data[at] = mask.merge(self.data[at], value);
            }
            SIOCNT => {
                self.control = mask.merge_writable(self.control, value, SIOCNT_WRITABLE);
                self.start(interrupts);
            }
            SIODATA8 => self.send = mask.merge(self.send, value),
            RCNT => self.rcnt = mask.merge_writable(self.rcnt, value, RCNT_WRITABLE),
            JOYCNT => self.joycnt = mask.merge_writable(self.joycnt, value, JOYCNT_WRITABLE),
            JOY_FIRST..JOYSTAT => {
                let at = ((offset - JOY_FIRST) / HALFWORD) as usize;
                self.joy[at] = mask.merge(self.joy[at], value);
                if offset >= JOY_TRANS {
                    self.joystat |= JOYSTAT_TRANS_WRITTEN;
                }
            }
            JOYSTAT => self.joystat = mask.merge_writable(self.joystat, value, JOYSTAT_WRITABLE),
            _ => unreachable!("no serial register at IO offset {offset:#x}"),
        }
    }

    fn mode(&self) -> Mode {
        match (RCNT_MODE.get(self.rcnt), SIOCNT_MODE.get(self.control)) {
            (0b10, _) => Mode::GeneralPurpose,
            (0b11, _) => Mode::JoyBus,
            (_, 0b00) => Mode::Normal8,
            (_, 0b01) => Mode::Normal32,
            (_, 0b10) => Mode::MultiPlayer,
            _ => Mode::Uart,
        }
    }

    /// `SIOCNT` as read: the written bits, with the mode's read-only bits as a lone console has
    /// them.
    fn siocnt(&self) -> u16 {
        match self.mode() {
            Mode::Normal8 | Mode::Normal32 => self.control & !NORMAL_READ_ONLY | SI_HIGH,
            Mode::MultiPlayer => self.control & !MULTI_READ_ONLY,
            Mode::Uart => self.control & !UART_READ_ONLY | RECEIVE_EMPTY,
            // "the separate bits of SIOCNT still exist and are read- and/or write-able".
            Mode::GeneralPurpose | Mode::JoyBus => self.control,
        }
    }

    /// `RCNT` as read: in general-purpose mode, input pins read high (pulled up, nothing
    /// attached); otherwise as written (GBATEK: "Undocumented", *verify*).
    fn rcnt(&self) -> u16 {
        if self.mode() != Mode::GeneralPurpose {
            return self.rcnt;
        }
        let inputs = !PIN_DIRECTION.get(self.rcnt) & PIN_DATA.mask();
        self.rcnt | inputs
    }

    /// A transfer the start bit asks for, if a lone console can complete it: now, with the
    /// interrupt if enabled.
    fn start(&mut self, interrupts: &mut Interrupts) {
        if !START.flag(self.control) {
            return;
        }
        match self.mode() {
            Mode::Normal8 | Mode::Normal32 if !INTERNAL_CLOCK.flag(self.control) => return, // nothing clocks it
            Mode::Normal8 => self.send |= NOTHING_8,
            Mode::Normal32 => self.data[..2].fill(NOTHING),
            Mode::MultiPlayer => self.data = [self.send, NOTHING, NOTHING, NOTHING],
            // UART's bit 7 is the data length; general-purpose and JOY bus don't use SIOCNT.
            Mode::Uart | Mode::GeneralPurpose | Mode::JoyBus => return,
        }
        START.set_flag(&mut self.control, false);
        if IRQ_ENABLE.flag(self.control) {
            interrupts.request(Interrupt::Serial);
        }
    }
}

#[cfg(test)]
mod tests;
