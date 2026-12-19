//! Timers: four 16-bit counters, counting cycles (through a prescaler) or the overflows of the
//! timer below.
//!
//! Each timer has two registers: `CNT_L` (writes set the reload value, reads give the counter)
//! and `CNT_H` (control). Values from GBATEK ("GBA Timers").
//!
//! So far: the registers, counting cycles, the overflow (an event: the reload, the IRQ), and
//! cascade (a count-up timer counting the overflows of the timer below).
//! Writes while running: a reload waits for the next overflow; a prescaler or count-up change
//! rebases the counter at the write.
//!
//! An overflow is a `TimerEvent::Overflow`. Scheduling mode predicts it.
//! Polling mode pushes it when the counted counter wraps (`poll`).
//! Both handle it the same way (`on_event`).

use super::clocked::{Clocked, Signals, Timing};
use super::interrupts::Interrupt;
use super::io::ByteMask;
use super::scheduler::Scheduler;
use crate::field::Field;
use crate::state::TimerState;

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

/// Each prescaler setting's cycles per count, as a power of two: 1, 64, 256, 1024.
const PRESCALER_SHIFTS: [u32; 4] = [0, 6, 8, 10];

/// Where the 16-bit counter overflows: one past its largest value (0x10000).
const OVERFLOW: u64 = 1 << u16::BITS;

/// The interrupt each timer requests on overflow (`CNT_H` bit 6).
const OVERFLOW_INTERRUPTS: [Interrupt; TIMERS] = [Interrupt::Timer0, Interrupt::Timer1, Interrupt::Timer2, Interrupt::Timer3];

/// The timers' events.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TimerEvent {
    /// Timer `n`'s counter goes past 0xFFFF: it reloads.
    Overflow(usize),
}

/// Suppose that the counter was initially at 'base'. `count_on(base: u16, reload: u16, ticks: u64)`
/// returns the counter value after N `ticks` have passed since base.
fn count_on(base: u16, reload: u16, ticks: u64) -> u16 {
    let to_first_overflow = OVERFLOW - base as u64;
    if ticks < to_first_overflow {
        return (base as u64 + ticks) as u16;
    }
    let period = OVERFLOW - reload as u64;
    // After the first overflow, the counter cycles through `reload..=u16::MAX`.
    (reload as u64 + (ticks - to_first_overflow) % period) as u16
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Timer {
    /// Copied into the counter when the timer starts and when it overflows. Write-only.
    reload: u16,
    /// `CNT_H`.
    control: u16,
    /// In Scheduling mode, while counting cycles:
    ///     the counter at time `since`; the current counter is calculated 
    /// Polling Mode or not counting:
    ///     the counter itself.
    base: u16,
    /// Scheduling mode: when the counter was `base`.
    since: u64,
    /// Polling mode: cycles counted towards the next count.
    prescaler_count: u32,
}

impl Timer {
    /// Cycles per count, as a power of two.
    fn shift(&self) -> u32 {
        PRESCALER_SHIFTS[PRESCALER.get(self.control) as usize]
    }

    /// Scheduling mode, counting cycles: when the counter next overflows.
    fn next_overflow(&self) -> u64 {
        self.since + ((OVERFLOW - self.base as u64) << self.shift())
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Timers {
    timers: [Timer; TIMERS],
    /// Which way the counters are kept in sync
    timing: Timing,
}

/// Whether timer `n` should be counting cycles. 
fn counts_cycles(n: usize, timer: &Timer) -> bool {
    START.flag(timer.control) && !counts_up(n, timer)
}

/// Whether timer `n` is in count-up mode. Timer 0 has no lower counter
fn counts_up(n: usize, timer: &Timer) -> bool {
    n > 0 && COUNT_UP.flag(timer.control)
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
    /// Stopped timers.
    pub fn new(timing: Timing) -> Timers {
        Timers { timers: [Timer::default(); TIMERS], timing }
    }

    /// Timer `n`'s counter at time `now`.
    fn counter(&self, n: usize, now: u64) -> u16 {
        let timer = &self.timers[n];
        if self.timing == Timing::Polling || !counts_cycles(n, timer) {
            return timer.base;
        }
        count_on(timer.base, timer.reload, (now - timer.since) >> timer.shift())
    }

    /// Every timer as it is at time `now`, for snapshots.
    pub fn state(&self, now: u64) -> [TimerState; TIMERS] {
        std::array::from_fn(|n| {
            let timer = &self.timers[n];
            TimerState {
                counter: self.counter(n, now),
                reload: timer.reload,
                control: timer.control,
                running: START.flag(timer.control),
                count_up: counts_up(n, timer),
                cycles_per_count: 1 << timer.shift(),
                irq: IRQ_ON_OVERFLOW.flag(timer.control),
            }
        })
    }

    /// Read the register at IO `offset` at time `now`
    /// read the counter, not the reload.
    pub fn read(&self, offset: u32, now: u64) -> u16 {
        let (n, register) = locate(offset);
        match register {
            Register::Counter => self.counter(n, now),
            Register::Control => self.timers[n].control,
        }
    }

    /// Write the register at IO `offset`, at `scheduler.now`. `CNT_L` sets the reload only; the
    /// counter takes it when the timer starts (start 0 -> 1) or overflows.
    /// Stopping freezes the counter at its value now.
    /// A `CNT_H` write changes when the timer next overflows, so in scheduling mode it replaces
    /// (or cancels) the pending overflow. Polling mode predicts nothing.
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, scheduler: &mut Scheduler) {
        let now = scheduler.now;
        let (n, register) = locate(offset);
        let counter = self.counter(n, now);
        let timer = &mut self.timers[n];
        match register {
            Register::Counter => timer.reload = mask.merge(timer.reload, value),
            Register::Control => {
                let old = *timer;
                timer.control = mask.merge_writable(timer.control, value, CONTROL_BITS);
                match (START.flag(old.control), START.flag(timer.control)) {
                    (false, true) => {
                        timer.base = timer.reload;
                        timer.since = now;
                        timer.prescaler_count = 0;
                    }
                    (true, false) => timer.base = counter,
                    // Running, and how it counts changed (the prescaler, or cycles vs the
                    // overflows below): rebase. A partial prescaler count is lost (*verify*). An IRQ
                    // bit change alone keeps everything, prescaler progress included.
                    (true, true) if old.shift() != timer.shift() || counts_up(n, &old) != counts_up(n, timer) => {
                        timer.base = counter;
                        timer.since = now;
                        timer.prescaler_count = 0;
                    }
                    _ => {}
                }
                self.reschedule(n, scheduler);
            }
        }
    }

    /// Scheduling mode: replace timer `n`'s pending overflow with its next one,
    /// or cancel the overflow if the timer isn't counting cycles.
    fn reschedule(&self, n: usize, scheduler: &mut Scheduler) {
        if self.timing != Timing::Scheduling {
            return;
        }
        let event = TimerEvent::Overflow(n).into();
        let timer = &self.timers[n];
        if counts_cycles(n, timer) {
            scheduler.schedule(event, timer.next_overflow());
        } else {
            scheduler.cancel(event);
        }
    }
}

impl Clocked for Timers {
    type Event = TimerEvent;

    /// Power-on: every timer is stopped, so there's nothing to predict.
    fn start(&mut self, _scheduler: &mut Scheduler) {}

    /// What happens when timer `n` overflows:
    /// 1. If its IRQ is enabled, request it.
    /// 2. If the timer above is started and counting up, that timer counts one.
    /// 3. If that count makes the timer above overflow too, it reloads, and its overflow is
    ///    queued as a follow-up event (`Signals::follow_up`), handled right after this one.
    ///
    /// The follow-up runs these same steps for the timer above, so an overflow climbs the
    /// chain one timer per event, and every overflow shows up in the timeline.
    fn on_event(&mut self, event: TimerEvent, signals: &mut Signals) {
        let TimerEvent::Overflow(n) = event;
        if IRQ_ON_OVERFLOW.flag(self.timers[n].control) {
            signals.interrupts.request(OVERFLOW_INTERRUPTS[n]);
        }
        let above = n + 1;
        let Some(timer) = self.timers.get_mut(above) else { return }; // timer 3: none above
        if !(START.flag(timer.control) && counts_up(above, timer)) {
            return;
        }
        if timer.base < u16::MAX {
            timer.base += 1;
        } else {
            timer.base = timer.reload;
            signals.follow_up(TimerEvent::Overflow(above).into());
        }
    }

    /// A count-up timer's overflow predicts nothing: it was reloaded by the handler below, and
    /// its next overflow comes from the timer below, not from time.
    fn schedule_next(&mut self, event: TimerEvent, at: u64, scheduler: &mut Scheduler) {
        let TimerEvent::Overflow(n) = event;
        if !counts_cycles(n, &self.timers[n]) {
            return;
        }
        let timer = &mut self.timers[n];
        timer.base = timer.reload;
        timer.since = at;
        scheduler.schedule(event.into(), timer.next_overflow());
    }

    /// Polling mode, once per cycle: every timer counting cycles counts one, and counts on
    /// when its prescaler is reached; at an overflow it loads its reload and pushes the event.
    fn poll(&mut self, scheduler: &mut Scheduler) {
        for (n, timer) in self.timers.iter_mut().enumerate() {
            if !counts_cycles(n, timer) {
                continue;
            }
            timer.prescaler_count += 1;
            if timer.prescaler_count == 1 << timer.shift() {
                timer.prescaler_count = 0;
                if timer.base == u16::MAX {
                    timer.base = timer.reload;
                    scheduler.push(TimerEvent::Overflow(n).into(), scheduler.now);
                } else {
                    timer.base += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
