//! The queue: ordering, ties, replacement, and a random comparison against a naive model.

use super::*;
use crate::test_rng::{seeded, RngExt};
use Event::{HBlankStart, LineEnd};

#[test]
fn pops_in_time_order_whatever_the_scheduling_order() {
    let mut s = Scheduler::default();
    s.schedule(LineEnd, 30);
    s.schedule(HBlankStart, 10);
    s.now = 100;
    assert_eq!(s.drain_due(), [(10, HBlankStart), (30, LineEnd)]);
}

#[test]
fn nothing_pops_before_it_is_due() {
    let mut s = Scheduler::default();
    s.schedule(HBlankStart, 10);
    s.now = 9;
    assert_eq!(s.pop_due(), None);
    s.tick(1);
    assert_eq!(s.pop_due(), Some((10, HBlankStart)), "due exactly at its time");
    assert_eq!(s.pop_due(), None);
}

/// Same-cycle events pop in declaration order, so the two filling modes can't disagree.
#[test]
fn ties_pop_in_declaration_order() {
    for order in [[HBlankStart, LineEnd], [LineEnd, HBlankStart]] {
        let mut s = Scheduler::default();
        for event in order {
            s.schedule(event, 5);
        }
        s.now = 5;
        assert_eq!(s.drain_due(), [(5, HBlankStart), (5, LineEnd)], "scheduled as {order:?}");
    }
}

#[test]
fn scheduling_again_replaces() {
    let mut s = Scheduler::default();
    s.schedule(LineEnd, 10);
    s.schedule(LineEnd, 50);
    s.now = 20;
    assert_eq!(s.pop_due(), None, "the occurrence at 10 was replaced");
    s.now = 50;
    assert_eq!(s.drain_due(), [(50, LineEnd)], "and only one remains");
}

#[test]
fn cancel_and_next_due() {
    let mut s = Scheduler::default();
    assert_eq!(s.next_due(), None);
    s.schedule(LineEnd, 40);
    s.schedule(HBlankStart, 20);
    assert_eq!(s.next_due(), Some(20));
    s.cancel(HBlankStart);
    assert_eq!(s.next_due(), Some(40));
    s.cancel(HBlankStart); // not pending: no effect
    assert_eq!(s.next_due(), Some(40));
    s.cancel(LineEnd);
    assert_eq!(s.next_due(), None);
}

/// Events scheduled in the past (polling pushes at `now`; a late reschedule can land behind)
/// are due straight away.
#[test]
fn past_events_are_due_immediately() {
    let mut s = Scheduler::default();
    s.now = 100;
    s.schedule(HBlankStart, 60);
    s.schedule(LineEnd, 100);
    assert_eq!(s.drain_due(), [(60, HBlankStart), (100, LineEnd)]);
}

/// Random schedules, cancels, ticks and pops, against the most obvious possible queue: an
/// unsorted list searched for its minimum.
#[test]
fn matches_a_naive_queue() {
    const EVENTS: [Event; 2] = [HBlankStart, LineEnd];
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
