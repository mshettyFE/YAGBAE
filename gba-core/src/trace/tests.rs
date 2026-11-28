//! The ring, the shared sequence counter, the merged view, and the text form.

use super::*;
use crate::state::PpuEvent;

const HBLANK_START: Event = Event::Ppu(PpuEvent::HBlankStart);
const LINE_END: Event = Event::Ppu(PpuEvent::LineEnd);

#[test]
fn ring_keeps_the_newest_entries_oldest_first() {
    let mut ring = Ring::new(3);
    for n in 1..=5 {
        ring.record(n);
    }
    assert_eq!(ring.iter().copied().collect::<Vec<_>>(), [3, 4, 5], "the two oldest dropped");
}

#[test]
#[should_panic(expected = "at least one entry")]
fn ring_needs_room() {
    let _: Ring<u8> = Ring::new(0);
}

/// The counter is shared: recording into two rings of different kinds interleaves their
/// sequence numbers in the order the recordings happened. (A stand-in second ring, since the
/// timeline only has events so far.)
#[test]
fn sequence_numbers_are_shared_across_rings() {
    let mut next_seq = 0;
    let mut events = Ring::new(10);
    let mut other = Ring::new(10);
    record(&mut next_seq, &mut events, 5, HBLANK_START);
    record(&mut next_seq, &mut other, 5, 'a'); // same cycle: the order comes from the counter
    record(&mut next_seq, &mut events, 9, LINE_END);
    fn seqs<K>(ring: &Ring<Record<K>>) -> Vec<u64> {
        ring.iter().map(|r| r.seq).collect()
    }
    assert_eq!(seqs(&events), [0, 2]);
    assert_eq!(seqs(&other), [1]);
}

/// The merged view is in recording order, numbered by the shared counter.
#[test]
fn merged_view_in_order() {
    let mut timeline = Timeline::new(10);
    timeline.event(960, HBLANK_START);
    timeline.event(1232, LINE_END);
    let merged = timeline.merged();
    let summary: Vec<(u64, u64, TimelineKind)> = merged.iter().map(|e| (e.seq, e.time, e.kind)).collect();
    assert_eq!(summary, [(0, 960, TimelineKind::Event(HBLANK_START)), (1, 1232, TimelineKind::Event(LINE_END))]);
}

/// Dropping old entries doesn't renumber: sequence numbers keep counting.
#[test]
fn a_full_ring_keeps_counting() {
    let mut timeline = Timeline::new(2);
    for time in 0..5 {
        timeline.event(time, LINE_END);
    }
    let seqs: Vec<u64> = timeline.merged().iter().map(|e| e.seq).collect();
    assert_eq!(seqs, [3, 4]);
}

#[test]
fn entries_print_one_per_line() {
    let entry = TimelineEntry { seq: 7, time: 1232, kind: TimelineKind::Event(LINE_END) };
    assert_eq!(entry.to_string(), "        1232  event Ppu(LineEnd)");
}
