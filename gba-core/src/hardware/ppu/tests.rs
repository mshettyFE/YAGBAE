//! PPU timing through `Hardware`, in both timing modes: events from power-on, the blanking
//! periods and the line counter across a frame, a closed-form check over long gaps, and the
//! two modes handling identical event streams.

use super::*;
use crate::bus::Bus;
use crate::hardware::Hardware;
use crate::hardware::clocked::Timing;
use crate::test_rng::{seeded, RngExt};

const LINE: u64 = DOTS_PER_LINE as u64;
const FRAME: u64 = LINE * LINES_PER_FRAME as u64;
const MODES: [Timing; 2] = [Timing::Scheduling, Timing::Polling];

/// `(vblank, hblank, vcount)` at time `t` (from power-on): move time there, then run what's due,
/// as at a sync point.
fn state_at(hw: &mut Hardware, t: u64) -> (bool, bool, u16) {
    let mut cycles = t - hw.scheduler.now;
    while cycles > 0 {
        let step = cycles.min(u32::MAX as u64);
        hw.internal_cycles(step as u32);
        cycles -= step;
    }
    hw.run_due_events();
    (hw.ppu.in_vblank(), hw.ppu.in_hblank(), hw.ppu.vcount())
}

/// Random sync times over `frames` frames: mostly short gaps, sometimes up to two frames.
fn sync_times(seed: u64, frames: u64) -> Vec<u64> {
    let mut rng = seeded(seed);
    let mut times = Vec::new();
    let mut t = 0;
    while t < frames * FRAME {
        t += if rng.random_range(0..10) == 0 { rng.random_range(0..2 * FRAME) } else { rng.random_range(1..2000) };
        times.push(t);
    }
    times
}

/// Scheduling seeds line 0's events; polling starts with an empty queue and finds them.
#[test]
fn power_on() {
    assert_eq!(Hardware::new(Timing::Scheduling).scheduler.next_due(), Some(HBLANK_START_DOT as u64));
    assert_eq!(Hardware::new(Timing::Polling).scheduler.next_due(), None);
}

#[test]
fn hblank_starts_at_dot_960_and_ends_with_the_line() {
    for timing in MODES {
        let mut hw = Hardware::new(timing);
        assert_eq!(state_at(&mut hw, 959), (false, false, 0), "{timing:?}");
        assert_eq!(state_at(&mut hw, 960), (false, true, 0), "{timing:?}");
        assert_eq!(state_at(&mut hw, LINE - 1), (false, true, 0), "{timing:?}");
        assert_eq!(state_at(&mut hw, LINE), (false, false, 1), "{timing:?}: next line");
        assert_eq!(state_at(&mut hw, LINE + 960), (false, true, 1), "{timing:?}");
    }
}

#[test]
fn vblank_spans_lines_160_to_226() {
    let line = |n: u64| n * LINE;
    for timing in MODES {
        let mut hw = Hardware::new(timing);
        assert_eq!(state_at(&mut hw, line(160) - 1), (false, true, 159), "{timing:?}");
        assert_eq!(state_at(&mut hw, line(160)), (true, false, 160), "{timing:?}");
        assert_eq!(state_at(&mut hw, line(227) - 1), (true, true, 226), "{timing:?}");
        assert_eq!(state_at(&mut hw, line(227)), (false, false, 227), "{timing:?}: over on the last line");
        assert_eq!(state_at(&mut hw, FRAME), (false, false, 0), "{timing:?}: wraps to line 0");
    }
}

/// At random times over several frames, the state matches the formula: line =
/// `(t / 1232) % 228`, dot = `t % 1232`. Includes long gaps between sync points (up to two
/// frames), so an event rescheduled from `now` instead of its due time would drift and fail.
#[test]
fn matches_the_closed_form() {
    for timing in MODES {
        let mut hw = Hardware::new(timing);
        for t in sync_times(0x00DD_0750, 20) {
            let (line, dot) = ((t / LINE) % LINES_PER_FRAME as u64, t % LINE);
            let expected = ((160..=226).contains(&line), dot >= 960, line as u16);
            assert_eq!(state_at(&mut hw, t), expected, "{timing:?}, t = {t} (line {line}, dot {dot})");
        }
    }
}

/// The scheduler equivalence check: with the same sync points, the two modes handle exactly the
/// same `(time, event)` stream. A wrong predicted time shows up as the first differing entry.
#[test]
fn both_modes_handle_the_same_events() {
    let mut scheduling = Hardware::new(Timing::Scheduling);
    let mut polling = Hardware::new(Timing::Polling);
    for t in sync_times(0x5EED_E0E1, 10) {
        assert_eq!(state_at(&mut scheduling, t), state_at(&mut polling, t), "t = {t}");
    }
    let first_difference = scheduling.event_log.iter().zip(&polling.event_log).position(|(a, b)| a != b);
    assert_eq!(first_difference, None, "first differing event");
    assert_eq!(scheduling.event_log.len(), polling.event_log.len());
    assert!(scheduling.event_log.len() > 2 * 228 * 9, "covers whole frames");
}
