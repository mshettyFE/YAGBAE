//! Timers: four 16-bit counters, counting cycles (through a prescaler) or the overflows of the
//! timer below.
//!
//! Each timer has two registers: `CNT_L` (writes set the reload value, reads give the counter)
//! and `CNT_H` (control). Values from GBATEK ("GBA Timers").
//!
//! So far only the registers: a started timer is loaded with its reload but doesn't count yet.

use super::io::ByteMask;
use crate::field::Field;

/// The number of timers, 0 to 3.
pub const TIMERS: usize = 4;

/// The IO offsets of the timer registers: timer 0 `CNT_L` to timer 3 `CNT_H`.
pub const TIMERS_FIRST: u32 = 0x100;
pub const TIMERS_LAST: u32 = 0x10F;
const TIMER_BYTES: u32 = 4;
// The block is exactly the timers' registers, back to back.
const _: () = assert!(TIMERS_FIRST + TIMERS as u32 * TIMER_BYTES - 1 == TIMERS_LAST);

/// A timer's registers, as the dispatch delivers them (halfwords).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Register {
    /// `CNT_L`: reads the counter, writes the reload value.
    Counter,
    /// `CNT_H`.
    Control,
}

#[cfg(test)]
impl Register {
    /// The register's offset within its timer's 4 bytes: `locate`'s inverse, for tests.
    const fn offset(self) -> u32 {
        match self {
            Register::Counter => 0x0,
            Register::Control => 0x2,
        }
    }
}

/// `CNT_H`'s fields.
/// Cycles per count: 0 every cycle, 1 every 64, 2 every 256, 3 every 1024.
const PRESCALER: Field<u16> = Field::new(0, 2);
/// Count the previous timer's overflows instead of cycles. Never used by timer 0.
const COUNT_UP: Field<u16> = Field::bit(2);
const IRQ_ON_OVERFLOW: Field<u16> = Field::bit(6);
const START: Field<u16> = Field::bit(7);
/// The bits that exist: 0–2, 6, 7. Bit 2 is stored for timer 0 too (*verify* what it reads
/// back as there).
const CONTROL_BITS: u16 = PRESCALER.mask() | COUNT_UP.mask() | IRQ_ON_OVERFLOW.mask() | START.mask();
const _: () = assert!(CONTROL_BITS == 0x00C7);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Timer {
    /// Copied into the counter when the timer starts and when it overflows. Write-only.
    reload: u16,
    /// `CNT_H`.
    control: u16,
    /// The counter. (Once timers count, a running one's counter is computed from this and the
    /// time it was set; see `design/timers.md`.)
    base: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timers {
    timers: [Timer; TIMERS],
}

/// The timer and register an IO offset (halfword-aligned, as the dispatch delivers) names.
fn locate(offset: u32) -> (usize, Register) {
    debug_assert!((TIMERS_FIRST..=TIMERS_LAST).contains(&offset), "no timer register at IO offset {offset:#x}");
    let relative = offset - TIMERS_FIRST;
    let register = match relative % TIMER_BYTES {
        0x0 => Register::Counter,
        0x2 => Register::Control,
        _ => unreachable!("no timer register at IO offset {offset:#x} (not halfword-aligned)"),
    };
    ((relative / TIMER_BYTES) as usize, register)
}

impl Timers {
    /// Read the register at IO `offset`: the counter (not the reload), or the control.
    pub fn read(&self, offset: u32) -> u16 {
        let (n, register) = locate(offset);
        let timer = &self.timers[n];
        match register {
            Register::Counter => timer.base,
            Register::Control => timer.control,
        }
    }

    /// Write the register at IO `offset`. `CNT_L` sets the reload only; the counter takes it
    /// when the timer starts (start 0 -> 1) or overflows.
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask) {
        let (n, register) = locate(offset);
        let timer = &mut self.timers[n];
        match register {
            Register::Counter => timer.reload = mask.merge(timer.reload, value),
            Register::Control => {
                let was_started = START.flag(timer.control);
                timer.control = mask.merge_writable(timer.control, value, CONTROL_BITS);
                if !was_started && START.flag(timer.control) {
                    timer.base = timer.reload;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
