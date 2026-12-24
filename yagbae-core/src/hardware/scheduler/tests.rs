//! The queue: ordering, ties, replacement, and a random comparison against a naive model.

use super::*;
use crate::test_rng::{seeded, RngExt};

const HBLANK_START: Event = Event::Ppu(PpuEvent::HBlankStart);
const LINE_END: Event = Event::Ppu(PpuEvent::LineEnd);

#[test]
fn pops_in_time_order_whatever_the_scheduling_order() {
    let mut s = Scheduler::default();
    s.schedule(LINE_END, 30);
    s.schedule(HBLANK_START, 10);
    s.now = 100;
    assert_eq!(s.drain_due(), [(10, HBLANK_START), (30, LINE_END)]);
}

#[test]
fn nothing_pops_before_it_is_due() {
    let mut s = Scheduler::default();
    s.schedule(HBLANK_START, 10);
    s.now = 9;
    assert_eq!(s.pop_due(), None);
    s.tick(1);
    assert_eq!(s.pop_due(), Some((10, HBLANK_START)), "due exactly at its time");
    assert_eq!(s.pop_due(), None);
}

/// Same-cycle events pop in declaration order, so the two filling modes can't disagree.
#[test]
fn ties_pop_in_declaration_order() {
    for order in [[HBLANK_START, LINE_END], [LINE_END, HBLANK_START]] {
        let mut s = Scheduler::default();
        for event in order {
            s.schedule(event, 5);
        }
        s.now = 5;
        assert_eq!(s.drain_due(), [(5, HBLANK_START), (5, LINE_END)], "scheduled as {order:?}");
    }
}

#[test]
fn scheduling_again_replaces() {
    let mut s = Scheduler::default();
    s.schedule(LINE_END, 10);
    s.schedule(LINE_END, 50);
    s.now = 20;
    assert_eq!(s.pop_due(), None, "the occurrence at 10 was replaced");
    s.now = 50;
    assert_eq!(s.drain_due(), [(50, LINE_END)], "and only one remains");
}

#[test]
fn cancel_and_next_due() {
    let mut s = Scheduler::default();
    assert_eq!(s.next_due(), None);
    s.schedule(LINE_END, 40);
    s.schedule(HBLANK_START, 20);
    assert_eq!(s.next_due(), Some(20));
    s.cancel(HBLANK_START);
    assert_eq!(s.next_due(), Some(40));
    s.cancel(HBLANK_START); // not pending: no effect
    assert_eq!(s.next_due(), Some(40));
    s.cancel(LINE_END);
    assert_eq!(s.next_due(), None);
}

/// Events scheduled in the past (polling pushes at `now`; a late reschedule can land behind)
/// are due straight away.
#[test]
fn past_events_are_due_immediately() {
    let mut s = Scheduler::default();
    s.now = 100;
    s.schedule(HBLANK_START, 60);
    s.schedule(LINE_END, 100);
    assert_eq!(s.drain_due(), [(60, HBLANK_START), (100, LINE_END)]);
}

/// Random schedules, cancels, ticks and pops, against the most obvious possible queue: an
/// unsorted list searched for its minimum.
#[test]
fn matches_a_naive_queue() {
    const EVENTS: [Event; 2] = [HBLANK_START, LINE_END];
    let mut rng = seeded(0x5C4E_D01E);
    let mut s = Scheduler::default();
    let mut model: Vec<(u64, Event)> = Vec::new();
    for op in 0..100_000 {
        let event = EVENTS[rng.random_range(0..EVENTS.len())];
        match rng.random_range(0..4) {
            0 => {
                // Mostly the future, sometimes the past.
                let at = (s.now + rng.random_range(0..64)).saturating_sub(16);
                s.schedule(event, at);
                model.retain(|&(_, e)| e != event);
                model.push((at, event));
            }
            1 => {
                s.cancel(event);
                model.retain(|&(_, e)| e != event);
            }
            2 => s.tick(rng.random_range(0..8)),
            _ => {
                let expected = model.iter().copied().filter(|&(at, _)| at <= s.now).min();
                if let Some(entry) = expected {
                    model.retain(|&queued| queued != entry);
                }
                assert_eq!(s.pop_due(), expected, "op {op}");
            }
        }
        assert_eq!(s.next_due(), model.iter().map(|&(at, _)| at).min(), "op {op}");
    }
}

/// `push` keeps every occurrence (polling mode finds an event once per line, and several lines
/// can pass between sync points); they pop in time order.
#[test]
fn push_keeps_every_occurrence() {
    let mut s = Scheduler::default();
    s.push(LINE_END, 2464);
    s.push(LINE_END, 1232);
    s.push(HBLANK_START, 960);
    s.push(HBLANK_START, 2192);
    s.now = 3000;
    assert_eq!(s.drain_due(), [(960, HBLANK_START), (1232, LINE_END), (2192, HBLANK_START), (2464, LINE_END)]);
}

/// The snapshot lists what's pending, earliest first.
#[test]
fn state_snapshot() {
    let mut s = Scheduler::default();
    s.schedule(LINE_END, 1232);
    s.schedule(HBLANK_START, 960);
    s.now = 100;
    let snapshot = s.state();
    assert_eq!(snapshot.now, 100);
    assert_eq!(
        snapshot.pending,
        [(960, HBLANK_START), (1232, LINE_END)]
    );
}
