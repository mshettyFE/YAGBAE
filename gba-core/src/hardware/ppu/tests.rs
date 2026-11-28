//! PPU timing through `Hardware`, in both timing modes: events from power-on, the blanking
//! periods and the line counter across a frame, a closed-form check over long gaps, the two
//! modes handling identical event streams, and `DISPSTAT` / `VCOUNT` with the interrupts they
//! enable.

use super::*;
use crate::bus::Bus;
use crate::hardware::Hardware;
use crate::hardware::clocked::Timing;
use crate::hardware::interrupts::IF;
use crate::trace::TimelineCapacity;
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
    for hw in [&mut scheduling, &mut polling] {
        hw.enable_timeline(TimelineCapacity::all(1 << 16)); // room for everything this test handles
    }
    for t in sync_times(0x5EED_E0E1, 10) {
        assert_eq!(state_at(&mut scheduling, t), state_at(&mut polling, t), "t = {t}");
    }
    let (scheduling, polling) = (scheduling.timeline(), polling.timeline());
    let first_difference = scheduling.iter().zip(&polling).position(|(a, b)| a != b);
    assert_eq!(first_difference, None, "first differing event");
    assert_eq!(scheduling.len(), polling.len());
    assert!(scheduling.len() > 2 * 228 * 9, "covers whole frames");
    assert!(scheduling.len() < 1 << 16, "nothing dropped");
}

/// `IF`, as a game reads it.
fn requested(hw: &mut Hardware) -> u16 {
    hw.io_read::<u16>(IF)
}

/// `DISPSTAT`'s flags follow the PPU's state, and `VCOUNT` is the line. LYC is 0 at power-on,
/// so line 0 matches.
#[test]
fn dispstat_flags_and_vcount() {
    for timing in MODES {
        let mut hw = Hardware::new(timing);
        state_at(&mut hw, 960);
        assert_eq!(hw.io_read::<u16>(DISPSTAT), HBLANK_FLAG.put_flag(true) | VCOUNT_FLAG.put_flag(true), "{timing:?}: line 0, HBlank");
        state_at(&mut hw, 160 * LINE + 5);
        assert_eq!(hw.io_read::<u16>(DISPSTAT), VBLANK_FLAG.put_flag(true), "{timing:?}: line 160, start of VBlank");
        assert_eq!(hw.io_read::<u16>(VCOUNT), 160, "{timing:?}");
    }
}

/// Flags and `VCOUNT` are read-only; the enables and LYC are stored, including by byte.
#[test]
fn register_writes() {
    let mut hw = Hardware::default();
    hw.io_write::<u16>(DISPSTAT, 0xFFFF);
    assert_eq!(hw.io_read::<u16>(DISPSTAT), 0xFF38, "flags unchanged (none set; LYC 0xFF doesn't match line 0)");
    hw.io_write::<u8>(DISPSTAT + 1, 0x00); // LYC = 0, enables untouched
    assert_eq!(hw.io_read::<u16>(DISPSTAT), 0x0038 | VCOUNT_FLAG.put_flag(true), "a new LYC is compared straight away");
    hw.io_write::<u16>(VCOUNT, 0x1234);
    assert_eq!(hw.io_read::<u16>(VCOUNT), 0);
}

#[test]
fn interrupts_are_requested_only_when_enabled() {
    for timing in MODES {
        let mut hw = Hardware::new(timing);
        // Nothing enabled: a whole frame passes without requests.
        state_at(&mut hw, FRAME);
        assert_eq!(requested(&mut hw), 0, "{timing:?}");

        hw.io_write::<u16>(DISPSTAT, HBLANK_IRQ.put_flag(true) | VBLANK_IRQ.put_flag(true) | VCOUNT_IRQ.put_flag(true) | LYC.put(5));
        state_at(&mut hw, FRAME + 960);
        assert_eq!(requested(&mut hw), Interrupt::HBlank.bit(), "{timing:?}: HBlank on line 0");
        state_at(&mut hw, FRAME + 5 * LINE);
        assert_eq!(requested(&mut hw), Interrupt::HBlank.bit() | Interrupt::VCount.bit(), "{timing:?}: line 5 = LYC");
        hw.io_write::<u16>(IF, 0xFFFF); // acknowledge
        state_at(&mut hw, FRAME + 160 * LINE);
        assert_eq!(requested(&mut hw), Interrupt::HBlank.bit() | Interrupt::VBlank.bit(), "{timing:?}: entering VBlank");
        hw.io_write::<u16>(IF, 0xFFFF);
        state_at(&mut hw, FRAME + 200 * LINE + 960);
        assert_eq!(requested(&mut hw), Interrupt::HBlank.bit(), "{timing:?}: HBlank fires during VBlank too");
    }
}

/// The snapshot after configuring `DISPSTAT` and moving to line 5's HBlank.
#[test]
fn state_snapshot() {
    let mut hw = Hardware::default();
    hw.io_write::<u16>(DISPSTAT, VBLANK_IRQ.put_flag(true) | VCOUNT_IRQ.put_flag(true) | LYC.put(5));
    state_at(&mut hw, 5 * LINE + 960);
    let s = hw.ppu.state();
    assert_eq!((s.line, s.hblank, s.vblank), (5, true, false));
    assert_eq!((s.vblank_irq, s.hblank_irq, s.vcount_irq), (true, false, true));
    assert_eq!((s.match_line, s.line_matches), (5, true));
    assert_eq!(s.dispstat, hw.io_read::<u16>(DISPSTAT), "what a read returns");
}
