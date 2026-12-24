//! The frame sequencer's phase: which units each step clocks.

use super::*;

/// Over one 8-step cycle, each unit is clocked at its rate: length 256 Hz, sweep 128 Hz,
/// envelope 64 Hz, at the DMG's steps.
#[test]
fn each_unit_is_clocked_at_its_rate() {
    let mut sequencer = SoundFrameSequencer::default();
    let ticks: Vec<Tick> = (0..STEPS).map(|_| sequencer.tick()).collect();

    assert_eq!(ticks.iter().filter(|tick| tick.length).count(), 4, "256 Hz");
    assert_eq!(ticks.iter().filter(|tick| tick.sweep).count(), 2, "128 Hz");
    assert_eq!(ticks.iter().filter(|tick| tick.envelope).count(), 1, "64 Hz");

    // Length on the even steps, sweep on 2 and 6, envelope on 7.
    assert_eq!(
        ticks.iter().map(|tick| tick.length).collect::<Vec<_>>(),
        [true, false, true, false, true, false, true, false]
    );
    assert_eq!(
        ticks.iter().map(|tick| tick.sweep).collect::<Vec<_>>(),
        [false, false, true, false, false, false, true, false]
    );
    assert_eq!(
        ticks.iter().map(|tick| tick.envelope).collect::<Vec<_>>(),
        [false, false, false, false, false, false, false, true]
    );
}

/// The phase wraps at `STEPS`: the second cycle is the first again
#[test]
fn the_cycle_repeats() {
    let mut sequencer = SoundFrameSequencer::default();
    let ticks: Vec<Tick> = (0..2 * STEPS).map(|_| sequencer.tick()).collect();
    let (first, second) = ticks.split_at(STEPS as usize);
    assert_eq!(first, second, "the second cycle repeats the first");
    assert!(first.windows(2).any(|pair| pair[0] != pair[1]), "the cycle varies");
}
