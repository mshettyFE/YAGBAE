//! Tracing: recent history, kept in bounded ring buffers that can be switched on and off at any
//! time.
//!
//! Each kind of history has its own ring, so a noisy kind (IO polling, DMA) can't push out a
//! quiet one (events). A sequence number shared across the rings records the order entries
//! actually happened in, and reading merges the rings by it. See `design/debugging.md`,
//! "Tracing".

use std::collections::VecDeque;
use std::fmt;

use crate::state::Event;

/// A bounded history: once full, recording a new entry drops the oldest.
#[derive(Clone, Debug)]
pub(crate) struct Ring<T> {
    entries: VecDeque<T>,
    capacity: usize,
}

impl<T> Ring<T> {
    /// An empty ring holding at most `capacity` entries. Panics if `capacity` is 0.
    pub fn new(capacity: usize) -> Ring<T> {
        assert!(capacity > 0, "a trace needs room for at least one entry");
        Ring { entries: VecDeque::with_capacity(capacity), capacity }
    }

    pub fn record(&mut self, entry: T) {
        if self.entries.len() == self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    /// The entries, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.entries.iter()
    }
}

/// Storage: one ring's entry, with that ring's own payload type `K` (each ring holds one kind,
/// so no tag is needed). `TimelineEntry` is the same shape for the merged view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Record<K> {
    /// place in shared order
    seq: u64,
    /// When it happened
    time: u64, 
    /// What the data is
    what: K,
}

/// The hardware side's history: one ring per kind, and the counter they share.
#[derive(Clone, Debug)]
pub(crate) struct Timeline {
    /// effective shared uuid generator
    next_seq: u64,
    events: Ring<Record<Event>>,
    // Next: io: Ring<Record<IoAccess>>.
}

impl Timeline {
    /// Empty rings, each holding at most `capacity` entries.
    pub fn new(capacity: usize) -> Timeline {
        Timeline { next_seq: 0, events: Ring::new(capacity) }
    }

    /// A scheduler event was handled. `time` is when it was due.
    pub fn event(&mut self, time: u64, event: Event) {
        record(&mut self.next_seq, &mut self.events, time, event);
    }

    /// Every ring's entries, merged into the order they happened in, oldest first.
    pub fn merged(&self) -> Vec<TimelineEntry> {
        let mut entries: Vec<TimelineEntry> = public(&self.events).collect();
        // With more rings: `.chain(public(&self.io))` and so on.
        entries.sort_by_key(|entry| entry.seq);
        entries
    }
}

/// Stamp `what` with the next sequence number and `time`, into `ring`. Takes the counter and
/// the ring separately (not `&mut Timeline`) so it works for any of the timeline's rings.
fn record<K>(next_seq: &mut u64, ring: &mut Ring<Record<K>>, time: u64, what: K) {
    ring.record(Record { seq: *next_seq, time, what });
    *next_seq += 1;
}

/// A ring's entries as public timeline entries.
fn public<K: Copy + Into<TimelineKind>>(ring: &Ring<Record<K>>) -> impl Iterator<Item = TimelineEntry> + '_ {
    ring.iter().map(|record| TimelineEntry { seq: record.seq, time: record.time, kind: record.what.into() })
}

/// One thing that happened on the hardware side: an entry of the merged view. Unlike a ring's
/// `Record<K>`, one type for every kind (the payload is the `TimelineKind` enum), so entries from
/// different rings can share one ordered list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineEntry {
    /// Its place in the order things happened, across every kind. Counts from when tracing was
    /// switched on.
    pub seq: u64,
    /// When it happened, in cycles since power-on. For events, the time they were due (they're
    /// handled at the next sync point, at or after it).
    pub time: u64,
    pub kind: TimelineKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineKind {
    /// A scheduler event was handled.
    Event(Event),
    // Next: IoRead { offset, value }, IoWrite { offset, value, mask }.
}

impl From<Event> for TimelineKind {
    fn from(event: Event) -> TimelineKind {
        TimelineKind::Event(event)
    }
}

/// One line per entry: the time, then what happened.
impl fmt::Display for TimelineEntry {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.kind {
            TimelineKind::Event(event) => write!(f, "{:>12}  event {event:?}", self.time),
        }
    }
}

#[cfg(test)]
mod tests;
