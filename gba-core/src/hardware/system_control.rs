//! System control: `POSTFLG` and `HALTCNT`. See `design/halt.md`.
//!
//! Writing `HALTCNT` powers the CPU down. Halt: the loop lets time pass instead of running
//! instructions until an enabled interrupt is requested. Stop: nothing runs and no time passes
//! until the host's input requests one (the keypad interrupt). Values from GBATEK ("GBA System
//! Control").

use super::io::ByteMask;
use crate::field::Field;

/// The IO offset of the halfword holding `POSTFLG` (low byte) and `HALTCNT` (high byte).
pub const SYSTEM_CONTROL: u32 = 0x300;

/// `POSTFLG` bit 0, in the halfword: 0 on the first boot, 1 after. Bits 1–7 don't exist.
const POST_BOOT: Field<u16> = Field::bit(0);
/// `HALTCNT` bit 7, in the halfword: 0 Halt, 1 Stop. Bits 0–6 don't exist.
const STOP: Field<u16> = Field::bit(15);

/// The low-power state a `HALTCNT` write puts the CPU in.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerDown {
    /// The CPU waits for an interrupt; everything else runs.
    Halt,
    /// The clock is off: nothing runs, not even the PPU, timers or DMA, so only something from
    /// outside can request an interrupt to wake it: the keypad (Game Pak and serial wake-ups
    /// aren't modelled).
    Stop,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemControl {
    /// `POSTFLG` bit 0.
    post_boot: bool,
    /// Set by a `HALTCNT` write; cleared when the CPU runs again (`wake`).
    power_down: Option<PowerDown>,
}

impl SystemControl {
    /// `POSTFLG`, and `HALTCNT` (write-only: reads 0 until IO open bus exists, `bus.md`).
    pub fn read(&self) -> u16 {
        POST_BOOT.put_flag(self.post_boot)
    }

    /// The low byte writes `POSTFLG`. Any write reaching the high byte (`HALTCNT`) powers the
    /// CPU down, as bit 7 says; the loop sees it after the current instruction.
    pub fn write(&mut self, value: u16, mask: ByteMask) {
        if mask.bits() & POST_BOOT.mask() != 0 {
            self.post_boot = POST_BOOT.flag(value);
        }
        if mask.bits() & STOP.mask() != 0 {
            self.power_down = Some(if STOP.flag(value) { PowerDown::Stop } else { PowerDown::Halt });
        }
    }

    /// The state a `HALTCNT` write powered the CPU down to, if it hasn't run since.
    pub fn power_down(&self) -> Option<PowerDown> {
        self.power_down
    }

    /// The CPU runs again.
    pub fn wake(&mut self) {
        self.power_down = None;
    }

    /// As the BIOS leaves it: `POSTFLG` set (it's been booted).
    pub fn skip_bios(&mut self) {
        self.post_boot = true;
    }
}
