//! The two drivers, backdrop only, through `Hardware`, in both timing modes: which pixels a
//! write reaches, nothing drawn outside the visible lines, the HBlank DMA landing after the
//! line is drawn, and all four combinations drawing the same frames.

use super::super::frame::{CYCLES_PER_PIXEL, Frame, HEIGHT, WIDTH};
use super::super::{DOTS_PER_LINE, HBLANK_START_DOT, LINES_PER_FRAME, Rendering};
use crate::bus::{Access, Bus};
use crate::hardware::Hardware;
use crate::hardware::clocked::Timing;
use crate::test_rng::{RngExt, seeded};

const LINE: u64 = DOTS_PER_LINE as u64;
const PIXEL: u64 = CYCLES_PER_PIXEL as u64;
const FRAME: u64 = LINE * LINES_PER_FRAME as u64;
const TIMINGS: [Timing; 2] = [Timing::Scheduling, Timing::Polling];
const RENDERINGS: [Rendering; 2] = [Rendering::PerPixel, Rendering::CatchUp];
/// Palette RAM, entry 0: the backdrop.
const BACKDROP: u32 = 0x0500_0000;
const RED: u16 = 0x001F;
const BLUE: u16 = 0x7C00;

/// Every combination of timing and rendering.
fn combinations() -> impl Iterator<Item = (Timing, Rendering)> {
    TIMINGS.into_iter().flat_map(|timing| RENDERINGS.map(|rendering| (timing, rendering)))
}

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
/// charged). Events due by then are left pending, so the write's own sync point has to run
/// them first, as when a CPU instruction's write lands partway through a line.
fn write_backdrop_at(hw: &mut Hardware, t: u64, color: u16) {
    advance_to(hw, t);
    hw.write16(BACKDROP, color, Access::NonSeq);
}

/// A backdrop set before the first pixel fills the whole frame, and a frame runs through
/// VBlank without drawing there (a visible-line check gone wrong would panic on line 160).
#[test]
fn the_backdrop_fills_the_frame() {
    for (timing, rendering) in combinations() {
        let mut hw = Hardware::with_rendering(timing, rendering);
        write_backdrop_at(&mut hw, 0, RED);
        run_to(&mut hw, FRAME);
        assert!(hw.ppu.frame.pixels().iter().all(|&color| color == RED), "{timing:?}, {rendering:?}");
        assert_eq!(hw.ppu.frame.pixels().len(), WIDTH * HEIGHT);
    }
}

/// Pixel `x`'s time is the end of its cycles, `line start + 4 (x + 1)`, and events due at a
/// write's time run before it. So a write at `line start + 4k` reaches pixels `k` onwards:
/// at the line's start, all of them; at dot 960 (HBlank), none. Catch-up must agree.
#[test]
fn a_write_mid_line_reaches_the_pixels_after_it() {
    const Y: u64 = 5;
    for (timing, rendering) in combinations() {
        // The first pixel, the second, the middle, the last, and past the last (HBlank).
        for k in [0, 1, WIDTH / 2, WIDTH - 1, WIDTH] {
            let mut hw = Hardware::with_rendering(timing, rendering);
            write_backdrop_at(&mut hw, 0, BLUE);
            write_backdrop_at(&mut hw, Y * LINE + PIXEL * k as u64, RED);
            run_to(&mut hw, (Y + 1) * LINE);
            let line = hw.ppu.frame.line(Y as usize);
            let expected: Vec<u16> = (0..WIDTH).map(|x| if x < k { BLUE } else { RED }).collect();
            assert_eq!(line, expected, "{timing:?}, {rendering:?}, write at pixel {k}");
            assert!(hw.ppu.frame.line(Y as usize - 1).iter().all(|&color| color == BLUE), "{timing:?}, {rendering:?}: the line before");
        }
    }
}

/// One cycle short of a pixel's time still reaches it.
#[test]
fn a_write_one_cycle_before_a_pixel_reaches_it() {
    for (timing, rendering) in combinations() {
        let mut hw = Hardware::with_rendering(timing, rendering);
        write_backdrop_at(&mut hw, 0, BLUE);
        write_backdrop_at(&mut hw, PIXEL * 10 - 1, RED); // line 0, just before pixel 9's time
        run_to(&mut hw, LINE);
        assert_eq!(hw.ppu.frame.line(0)[8..10], [BLUE, RED], "{timing:?}, {rendering:?}");
    }
}

/// Catch-up draws only when forced: up to the beam on a write to an LCD register (any one,
/// even one that changes nothing drawn yet), and nothing in between.
#[test]
fn catch_up_draws_up_to_the_beam_on_an_lcd_write() {
    for timing in TIMINGS {
        let mut hw = Hardware::with_rendering(timing, Rendering::CatchUp);
        run_to(&mut hw, PIXEL * 50 + 2);
        assert_eq!(hw.ppu.pixels_drawn, 0, "{timing:?}: nothing forced it yet");
        hw.write16(0x0400_0010, 0, Access::NonSeq); // BG0HOFS
        assert_eq!(hw.ppu.pixels_drawn, 50, "{timing:?}: pixels 0-49 have had their time");
    }
}

/// HBlank DMA writing the backdrop: the line it starts on is already drawn (catch-up finishes
/// at `HBlankStart`, per pixel the last `Pixel` runs first), so only the next line changes.
#[test]
fn an_hblank_dma_changes_the_next_line() {
    const Y: u64 = 7;
    const DMA3: u32 = 0x0400_00D4;
    const SOURCE: u32 = 0x0300_0000;
    const HBLANK_START: u16 = 2 << 12;
    const ENABLE: u16 = 1 << 15;
    for (timing, rendering) in combinations() {
        let mut hw = Hardware::with_rendering(timing, rendering);
        write_backdrop_at(&mut hw, 0, BLUE);
        hw.poke(SOURCE, RED);
        run_to(&mut hw, Y * LINE + 100); // into line Y, before its HBlank
        hw.poke(DMA3, SOURCE);
        hw.poke(DMA3 + 4, BACKDROP);
        hw.poke(DMA3 + 8, 1u16);
        hw.poke(DMA3 + 10, HBLANK_START | ENABLE);
        run_to(&mut hw, Y * LINE + HBLANK_START_DOT as u64);
        assert!(hw.dma_active(), "{timing:?}, {rendering:?}: HBlank started the DMA");
        while hw.dma_active() {
            hw.dma_step();
        }
        run_to(&mut hw, (Y + 2) * LINE);
        assert!(hw.ppu.frame.line(Y as usize).iter().all(|&color| color == BLUE), "{timing:?}, {rendering:?}: line {Y}");
        assert!(hw.ppu.frame.line(Y as usize + 1).iter().all(|&color| color == RED), "{timing:?}, {rendering:?}: the next line");
    }
}

/// The frames drawn with `writes` (sorted by time) applied, one per frame, over `frames` frames.
fn frames_with(timing: Timing, rendering: Rendering, writes: &[(u64, u16)], frames: u64) -> Vec<Frame> {
    let mut hw = Hardware::with_rendering(timing, rendering);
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

/// Random backdrop writes at random times over two frames: all four combinations draw the
/// same frames as per pixel under scheduling, the reference.
#[test]
fn every_combination_draws_the_same_frames() {
    for seed in 0..8 {
        let mut rng = seeded(seed);
        let mut writes: Vec<(u64, u16)> = (0..200).map(|_| (rng.random_range(0..2 * FRAME), rng.random_range(0..=0x7FFF))).collect();
        writes.sort();
        let reference = frames_with(Timing::Scheduling, Rendering::PerPixel, &writes, 2);
        assert!(reference[1].pixels().iter().any(|&color| color != reference[1].pixel(0, 0)), "seed {seed}: the writes show");
        for (timing, rendering) in combinations() {
            assert_eq!(frames_with(timing, rendering, &writes, 2), reference, "seed {seed}, {timing:?}, {rendering:?}");
        }
    }
}
