//! The per-pixel driver, backdrop only, through `Hardware`: which pixels a palette write
//! reaches, nothing drawn outside the visible lines, and both timing modes drawing the same
//! frames.

use super::super::frame::{CYCLES_PER_PIXEL, Frame, HEIGHT, WIDTH};
use super::super::{DOTS_PER_LINE, LINES_PER_FRAME, Rendering};
use crate::bus::{Access, Bus};
use crate::hardware::Hardware;
use crate::hardware::clocked::Timing;
use crate::test_rng::{RngExt, seeded};

const LINE: u64 = DOTS_PER_LINE as u64;
const PIXEL: u64 = CYCLES_PER_PIXEL as u64;
const FRAME: u64 = LINE * LINES_PER_FRAME as u64;
const MODES: [Timing; 2] = [Timing::Scheduling, Timing::Polling];
/// Palette RAM, entry 0: the backdrop.
const BACKDROP: u32 = 0x0500_0000;
const RED: u16 = 0x001F;
const BLUE: u16 = 0x7C00;

/// Move time to `t` (from power-on) without running anything: events due by then wait for
/// the next sync point.
fn advance_to(hw: &mut Hardware, t: u64) {
    let mut cycles = t - hw.scheduler.now;
    while cycles > 0 {
        let step = cycles.min(u32::MAX as u64);
        hw.internal_cycles(step as u32);
        cycles -= step;
    }
}

/// Move time to `t` and run what's due, as at a sync point.
fn run_to(hw: &mut Hardware, t: u64) {
    advance_to(hw, t);
    hw.run_due_events();
}

/// Write the backdrop colour at time `t` exactly (the write lands before its own cost is
/// charged).
fn write_backdrop_at(hw: &mut Hardware, t: u64, color: u16) {
    advance_to(hw, t);
    hw.write16(BACKDROP, color, Access::NonSeq);
}

/// A backdrop set before the first pixel fills the whole frame, and a frame runs through
/// VBlank without drawing there (a visible-line check gone wrong would panic on line 160).
#[test]
fn the_backdrop_fills_the_frame() {
    for timing in MODES {
        let mut hw = Hardware::with_rendering(timing, Rendering::PerPixel);
        write_backdrop_at(&mut hw, 0, RED);
        run_to(&mut hw, FRAME);
        assert!(hw.ppu.frame.pixels().iter().all(|&color| color == RED), "{timing:?}");
        assert_eq!(hw.ppu.frame.pixels().len(), WIDTH * HEIGHT);
    }
}

/// Pixel `x`'s time is the end of its cycles, `line start + 4 (x + 1)`, and events due at a
/// write's time run before it. So a write at `line start + 4k` reaches pixels `k` onwards:
/// at the line's start, all of them; at dot 960 (HBlank), none.
#[test]
fn a_write_mid_line_reaches_the_pixels_after_it() {
    const Y: u64 = 5;
    for timing in MODES {
        // The first pixel, the second, the middle, the last, and past the last (HBlank).
        for k in [0, 1, WIDTH / 2, WIDTH - 1, WIDTH] {
            let mut hw = Hardware::with_rendering(timing, Rendering::PerPixel);
            write_backdrop_at(&mut hw, 0, BLUE);
            write_backdrop_at(&mut hw, Y * LINE + PIXEL * k as u64, RED);
            run_to(&mut hw, (Y + 1) * LINE);
            let line = hw.ppu.frame.line(Y as usize);
            let expected: Vec<u16> = (0..WIDTH).map(|x| if x < k { BLUE } else { RED }).collect();
            assert_eq!(line, expected, "{timing:?}, write at pixel {k}");
            assert!(hw.ppu.frame.line(Y as usize - 1).iter().all(|&color| color == BLUE), "{timing:?}: the line before");
        }
    }
}

/// One cycle short of a pixel's time still reaches it.
#[test]
fn a_write_one_cycle_before_a_pixel_reaches_it() {
    for timing in MODES {
        let mut hw = Hardware::with_rendering(timing, Rendering::PerPixel);
        write_backdrop_at(&mut hw, 0, BLUE);
        write_backdrop_at(&mut hw, PIXEL * 10 - 1, RED); // line 0, just before pixel 9's time
        run_to(&mut hw, LINE);
        assert_eq!(hw.ppu.frame.line(0)[8..10], [BLUE, RED], "{timing:?}");
    }
}

/// Catch-up isn't built yet: in that mode nothing is drawn.
#[test]
fn catch_up_draws_nothing_yet() {
    let mut hw = Hardware::new(Timing::Scheduling);
    write_backdrop_at(&mut hw, 0, RED);
    run_to(&mut hw, FRAME);
    assert!(hw.ppu.frame.pixels().iter().all(|&color| color == 0));
}

/// The frames drawn with `writes` (sorted by time) applied, one per frame, over `frames` frames.
fn frames_with(timing: Timing, writes: &[(u64, u16)], frames: u64) -> Vec<Frame> {
    let mut hw = Hardware::with_rendering(timing, Rendering::PerPixel);
    let mut pending = writes.iter().peekable();
    let mut drawn = Vec::new();
    for frame in 1..=frames {
        let frame_end = frame * FRAME;
        while let Some(&(t, color)) = pending.next_if(|&&(t, _)| t < frame_end) {
            // A write's cost moves time on, so a write due earlier lands now.
            let now = hw.scheduler.now;
            write_backdrop_at(&mut hw, t.max(now), color);
        }
        let now = hw.scheduler.now;
        run_to(&mut hw, frame_end.max(now));
        drawn.push(hw.ppu.frame.clone());
    }
    drawn
}

/// Random backdrop writes at random times over two frames: scheduling and polling draw the
/// same frames.
#[test]
fn both_timing_modes_draw_the_same_frames() {
    for seed in 0..8 {
        let mut rng = seeded(seed);
        let mut writes: Vec<(u64, u16)> = (0..200).map(|_| (rng.random_range(0..2 * FRAME), rng.random_range(0..=0x7FFF))).collect();
        writes.sort();
        let scheduling = frames_with(Timing::Scheduling, &writes, 2);
        assert_eq!(scheduling, frames_with(Timing::Polling, &writes, 2), "seed {seed}");
        assert!(scheduling[1].pixels().iter().any(|&color| color != scheduling[1].pixel(0, 0)), "seed {seed}: the writes show");
    }
}
