//! The contract for devices that produce events: things happen to them at times no bus access
//! or other event caused (the PPU's scanlines, timer overflows, the sound sequencer). Devices
//! that only react (interrupts, wait states, DMA) don't implement it. See `design/scheduler.md`,
//! "Producers and consumers".
//!
//! The trait's shape enforces the scheduler's rules:
//! - Both filling modes exist for every producer: `schedule_next` (scheduling, the real mode)
//!   and `poll` (polling, the reference it's checked against).
//! - Handlers can't predict: `on_event` gets the consumers it may signal, not the scheduler. If
//!   a handler scheduled its own next occurrence, polling mode would run that prediction too,
//!   and the equivalence test would compare the prediction with itself. The one thing a
//!   handler may queue is a follow-up due *now* (`Signals::follow_up`): an effect of this
//!   event, the same in both modes, not a guess about the future.

use super::dma::Dma;
use super::interrupts::Interrupts;
use super::scheduler::{Event, Scheduler};

/// A device with time-driven state.
pub trait Clocked {
    /// This device's events. The scheduler's `Event` wraps one variant per device.
    type Event: Copy + Into<Event>;

    /// Power-on, scheduling mode: seed the first events.
    fn start(&mut self, scheduler: &mut Scheduler);

    /// The effects of `event` (set flags, request interrupts, trigger DMA, a follow-up event).
    /// Shared by both modes. No scheduler access.
    fn on_event(&mut self, event: Self::Event, signals: &mut Signals);

    /// Scheduling mode, after `event` (due at `at`) has been handled: schedule what follows,
    /// computed from `at` rather than `now` so late handling never drifts.
    fn schedule_next(&mut self, event: Self::Event, at: u64, scheduler: &mut Scheduler);

    /// Polling mode, once per cycle: advance the device's counters by one cycle and push the
    /// events whose condition hits now, stamped `scheduler.now`. Use `Scheduler::push`, not
    /// `schedule`: several occurrences can pile up between sync points, and replacing would
    /// lose all but the last.
    fn poll(&mut self, scheduler: &mut Scheduler);
}

/// What an event handler may signal: the consumers, and one follow-up event. `Hardware` builds
/// it by splitting borrows of its own fields.
pub struct Signals<'a> {
    /// When the event being handled was due: its own time, not `now` (which may be later, at
    /// the sync point).
    pub at: u64,
    pub interrupts: &'a mut Interrupts,
    /// For the VBlank / HBlank start triggers.
    pub dma: &'a mut Dma,
    // Later: sound FIFOs.
    /// See `follow_up`. Taken by `Hardware` after the handler returns.
    follow_up: Option<Event>,
}

impl<'a> Signals<'a> {
    pub fn new(at: u64, interrupts: &'a mut Interrupts, dma: &'a mut Dma) -> Signals<'a> {
        Signals { at, interrupts, dma, follow_up: None }
    }

    /// Queue `event` due at the same time as the event being handled. One per handler to prevent
    /// infinite recursion.
    pub fn follow_up(&mut self, event: Event) {
        debug_assert!(self.follow_up.is_none(), "one follow-up per handler: {:?} then {event:?}", self.follow_up);
        self.follow_up = Some(event);
    }

    /// The follow-up the handler asked for, if any.
    pub fn take_follow_up(&mut self) -> Option<Event> {
        self.follow_up.take()
    }
}

/// How producers fill the scheduler's queue. Chosen by `Hardware` at construction.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Timing {
    /// Producers predict their events (`start`, `schedule_next`).
    #[default]
    Scheduling,
    /// Producers count every cycle and push events as they happen (`poll`).
    Polling,
}

/// Handle one event: the device's effects, then, when scheduling, its prediction of what
/// follows. When polling, `poll` finds the next occurrence instead.
pub fn dispatch<D: Clocked>(device: &mut D, event: D::Event, at: u64, signals: &mut Signals, scheduler: &mut Scheduler, timing: Timing) {
    device.on_event(event, signals);
    if timing == Timing::Scheduling {
        device.schedule_next(event, at, scheduler);
    }
}
