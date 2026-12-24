//! Time, and the queue of device work waiting for it.
//!
//! The queue doesn't care how it gets filled: devices either predict events ahead of time
//! (scheduling, the real mode) or push them the moment a cycle counter hits (polling, the
//! reference). Either way, `Hardware` pops due events at
//! the sync points and hands them to the owning device. See `design/scheduler.md`.

pub use super::apu::ApuEvent;
pub use super::ppu::PpuEvent;
pub use super::timers::TimerEvent;
use crate::state;

/// Work a device has to do at a given time: one variant per producing device (see
/// `clocked.rs`), wrapping that device's own events.
///
///NOTE: If events happen at same time step, the declaration order of Event
///breaks the tie: by device first (the order of the variants here), then by the device's own
///event (the order of its variants).
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Event {
    Ppu(PpuEvent),
    Timer(TimerEvent),
    Apu(ApuEvent),
}

impl From<PpuEvent> for Event {
    fn from(event: PpuEvent) -> Event {
        Event::Ppu(event)
    }
}

impl From<TimerEvent> for Event {
    fn from(event: TimerEvent) -> Event {
        Event::Timer(event)
    }
}

impl From<ApuEvent> for Event {
    fn from(event: ApuEvent) -> Event {
        Event::Apu(event)
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
pub struct Scheduler {
    /// Cycles since power-on.
    pub now: u64,
    /// Pending `(time, event)`, sorted earliest first, so the next one due is at the front.
    /// When scheduling, each event value appears at most once (`schedule` replaces); when
    /// polling, occurrences can pile up between sync points (`push`). Should stay small
    queue: Vec<(u64, Event)>,
}

impl Scheduler {
    pub fn tick(&mut self, cycles: u32) {
        self.now += cycles as u64;
    }

    /// Queue `event` for time `at`, replacing any pending occurrence of the same event: a new
    /// prediction supersedes the old one. For scheduling mode. `at` may be in the past; it's
    /// then due at the next sync point.
    pub fn schedule(&mut self, event: Event, at: u64) {
        self.cancel(event);
        self.push(event, at);
    }

    /// Queue `event` for time `at`, keeping any pending occurrences. 
    /// Use with polling mode, since
    /// an event that happens every line is found once per line, and several lines can pass
    /// between sync points: each occurrence must be handled, in order.
    pub fn push(&mut self, event: Event, at: u64) {
        let entry = (at, event);
        // Insert after every entry that pops before this one.
        let index = self.queue.partition_point(|&queued| queued <= entry);
        self.queue.insert(index, entry);
    }

    /// Remove `event` if it's pending.
    pub fn cancel(&mut self, event: Event) {
        self.queue.retain(|&(_, queued)| queued != event);
    }

    /// The earliest pending event if it's due (time <= `now`), removed from the queue.
    pub fn pop_due(&mut self) -> Option<(u64, Event)> {
        match self.queue.first() {
            Some(&(at, _)) if at <= self.now => Some(self.queue.remove(0)),
            _ => None,
        }
    }

    /// Every due event, in pop order, removed from the queue. Test-only: `Hardware` must pop
    /// one at a time and handle each before the next, because a handler can schedule an event
    /// that's already due, which collecting up front would miss until the next sync point.
    #[cfg(test)]
    pub fn drain_due(&mut self) -> Vec<(u64, Event)> {
        std::iter::from_fn(|| self.pop_due()).collect()
    }

    /// Time and the pending queue, for snapshots.
    pub fn state(&self) -> state::SchedulerState {
        state::SchedulerState { now: self.now, pending: self.queue.clone() }
    }

    /// When the earliest pending event is due. For skipping idle time (halt, later).
    pub fn next_due(&self) -> Option<u64> {
        self.queue.first().map(|&(at, _)| at)
    }
}

#[cfg(test)]
mod tests;
