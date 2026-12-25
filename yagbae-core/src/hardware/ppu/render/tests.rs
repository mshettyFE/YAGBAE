//! The two drivers through `Hardware`, in both timing modes: which pixels a write reaches,
//! nothing drawn outside the visible lines, the HBlank DMA landing after the line is drawn
//! (on the backdrop alone), and all four combinations drawing the same frames under random
//! writes to everything drawing reads (the background palette, the bitmap modes' VRAM,
//! `DISPCNT`, `BG2CNT`, BG2's affine registers).

use super::super::frame::{Frame, HEIGHT, WIDTH};
use super::super::test_support::{
    BACKDROP, BG0CNT, BG0HOFS, BG2CNT, BG2PA, BG2PD, BG2X, BG2Y, BG3PA, BG3PD, BLDCNT, DISPCNT, FRAME, FRAME_1, GREEN_SWAP, IO, LINE, MODE_0, MODE_3, MODE_5,
    MOSAIC, ONE, PIXEL, SHOW_BG0, SHOW_BG2, TIMINGS, VRAM, WIN0_ON, WIN0H, combinations, run_to, write_at,
};
use super::super::{HBLANK_START_DOT, Rendering};
use crate::bus::{Access, Bus};
use crate::hardware::Hardware;
use crate::hardware::clocked::Timing;
use crate::test_rng::{RngExt, seeded};

/// The bitmap modes' part of VRAM: mode 3's 240 × 160 colours of 2 bytes, which also covers
/// both frames of modes 4 and 5.
const BITMAP_BYTES: u32 = (WIDTH * HEIGHT * 2) as u32;
/// Palette RAM's background half: 256 colours of 2 bytes.
const BG_PALETTE_BYTES: u32 = 256 * 2;
const RED: u16 = 0x001F;
const BLUE: u16 = 0x7C00;

/// A backdrop set before the first pixel fills the whole frame, and a frame runs through
/// VBlank without drawing there (a visible-line check gone wrong would panic on line 160).
#[test]
fn the_backdrop_fills_the_frame() {
    for (timing, rendering) in combinations() {
        let mut hw = Hardware::with_rendering(timing, rendering);
        write_at(&mut hw, 0, BACKDROP, RED);
        run_to(&mut hw, FRAME);
        assert!(hw.state.ppu.frame.pixels().iter().all(|&color| color == RED), "{timing:?}, {rendering:?}");
        assert_eq!(hw.state.ppu.frame.pixels().len(), WIDTH * HEIGHT);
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
            write_at(&mut hw, 0, BACKDROP, BLUE);
            write_at(&mut hw, Y * LINE + PIXEL * k as u64, BACKDROP, RED);
            run_to(&mut hw, (Y + 1) * LINE);
            let line = hw.state.ppu.frame.line(Y as usize);
            let expected: Vec<u16> = (0..WIDTH).map(|x| if x < k { BLUE } else { RED }).collect();
            assert_eq!(line, expected, "{timing:?}, {rendering:?}, write at pixel {k}");
            assert!(hw.state.ppu.frame.line(Y as usize - 1).iter().all(|&color| color == BLUE), "{timing:?}, {rendering:?}: the line before");
        }
    }
}

/// One cycle short of a pixel's time still reaches it.
#[test]
fn a_write_one_cycle_before_a_pixel_reaches_it() {
    for (timing, rendering) in combinations() {
        let mut hw = Hardware::with_rendering(timing, rendering);
        write_at(&mut hw, 0, BACKDROP, BLUE);
        write_at(&mut hw, PIXEL * 10 - 1, BACKDROP, RED); // line 0, just before pixel 9's time
        run_to(&mut hw, LINE);
        assert_eq!(hw.state.ppu.frame.line(0)[8..10], [BLUE, RED], "{timing:?}, {rendering:?}");
    }
}

/// A scrolling text background whose line crosses a tile and wraps at the map's edge: every
/// combination draws the same frame. A spot-check of the tile-row streaming's boundaries.
#[test]
fn a_scrolling_text_line_wraps_the_same_in_every_combination() {
    const SCREEN_BASE: u32 = 0x800;
    let frame = |timing, rendering| {
        let mut hw = Hardware::with_rendering(timing, rendering);
        // Four tiles, each one flat 4bpp colour (1..4), and a map cycling through them.
        for tile in 0..4u32 {
            for byte in 0..32u32 {
                hw.poke(VRAM + tile * 32 + byte, 0x11 * (tile as u16 + 1));
            }
        }
        for entry in 0..1024u32 {
            hw.poke(VRAM + SCREEN_BASE + 2 * entry, (entry % 4) as u16);
        }
        for colour in 1..16u16 {
            hw.poke(BACKDROP + 2 * colour as u32, colour << 10);
        }
        hw.poke(BG0CNT, 1u16 << 8); // character base 0, screen base 1, 16 colours
        hw.poke(BG0HOFS, 250u16); // pixels 0-5 in tile 31, then wrap to tile 0
        hw.poke(DISPCNT, MODE_0 | SHOW_BG0);
        run_to(&mut hw, FRAME);
        hw.state.ppu.frame.clone()
    };
    let reference = frame(Timing::Scheduling, Rendering::PerPixel);
    for (timing, rendering) in combinations() {
        assert_eq!(frame(timing, rendering), reference, "{timing:?}, {rendering:?}");
    }
}

/// Catch-up draws only when forced: up to the beam on a write to an LCD register (any one,
/// even one that changes nothing drawn yet), and nothing in between.
#[test]
fn catch_up_draws_up_to_the_beam_on_an_lcd_write() {
    for timing in TIMINGS {
        let mut hw = Hardware::with_rendering(timing, Rendering::CatchUp);
        run_to(&mut hw, PIXEL * 50 + 2);
        assert_eq!(hw.state.ppu.pixels_drawn, 0, "{timing:?}: nothing forced it yet");
        hw.write16(IO + 0x010, 0, Access::NonSeq); // BG0HOFS
        assert_eq!(hw.state.ppu.pixels_drawn, 50, "{timing:?}: pixels 0-49 have had their time");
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
        write_at(&mut hw, 0, BACKDROP, BLUE);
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
        assert!(hw.state.ppu.frame.line(Y as usize).iter().all(|&color| color == BLUE), "{timing:?}, {rendering:?}: line {Y}");
        assert!(hw.state.ppu.frame.line(Y as usize + 1).iter().all(|&color| color == RED), "{timing:?}, {rendering:?}: the next line");
    }
}

/// The frames drawn over `frames` frames from `writes` (`(time, address, value)`, sorted by
/// time), starting in mode 3 with BG2 shown and a pattern in its bitmap.
fn frames_with(timing: Timing, rendering: Rendering, writes: &[(u64, u32, u16)], frames: u64) -> Vec<Frame> {
    let mut hw = Hardware::with_rendering(timing, rendering);
    for offset in (0..BITMAP_BYTES).step_by(2) {
        hw.poke(VRAM + offset, (offset * 7 % 0x7FFF) as u16);
    }
    for offset in (2..BG_PALETTE_BYTES).step_by(2) {
        hw.poke(BACKDROP + offset, (offset * 13 % 0x7FFF) as u16);
    }
    hw.poke(DISPCNT, MODE_3 | SHOW_BG2);
    for register in [BG2PA, BG2PD, BG3PA, BG3PD] {
        hw.poke(register, ONE);
    }
    let mut pending = writes.iter().peekable();
    let mut drawn = Vec::new();
    for frame in 1..=frames {
        let frame_end = frame * FRAME;
        while let Some(&(t, addr, value)) = pending.next_if(|&&(t, _, _)| t < frame_end) {
            // A write's cost moves time on, so a write due earlier lands now.
            let now = hw.state.scheduler.now;
            write_at(&mut hw, t.max(now), addr, value);
        }
        let now = hw.state.scheduler.now;
        run_to(&mut hw, frame_end.max(now));
        drawn.push(hw.state.ppu.frame.clone());
    }
    drawn
}

/// One random write to something drawing reads. The affine
/// values stay mostly near the identity (steps of -2.0 to 2.0, reference points a little
/// past the bitmap's edges), so the bitmap stays partly on screen; the halves of a reference
/// point are written separately, as a 16-bit bus does.
fn random_write(rng: &mut impl RngExt) -> (u32, u16) {
    match rng.random_range(0..22) {
        0 | 1 => (BACKDROP + 2 * rng.random_range(0..BG_PALETTE_BYTES / 2), rng.random_range(0..=0x7FFF)),
        2..=5 => (VRAM + 2 * rng.random_range(0..BITMAP_BYTES / 2), rng.random()),
        6 => {
            let mode = rng.random_range(0..=MODE_5);
            // BG0-BG3 shown or not: bits 8-11; window 0, window 1, the OBJ window: bits 13-15.
            let shown = rng.random_range(0..16) * SHOW_BG0;
            let windows = rng.random_range(0..8) * WIN0_ON;
            // Bits 5, 6 (HBlank free, one-dimensional OBJ tiles) and 12 (OBJ shown).
            let obj = rng.random_range(0..4) << 5 | rng.random_range(0..2) << 12;
            // Bit 7, forced blank, now and then.
            let forced_blank = u16::from(rng.random_range(0..8) == 0) << 7;
            (DISPCNT, mode | [0, FRAME_1][rng.random_range(0..2)] | shown | windows | obj | forced_blank)
        }
        7 => (BG2CNT, rng.random()),
        // BG2's or BG3's affine block (0x10 apart): a parameter, or a reference point's half.
        8 => (BG2PA + 0x10 * rng.random_range(0..2) + 2 * rng.random_range(0..4), rng.random_range(-2 * ONE as i32..=2 * ONE as i32) as u16),
        // Any background's BGnCNT (2 bytes apart), or its HOFS / VOFS (8 halfwords from 0x010).
        9 => (BG0CNT + 2 * rng.random_range(0..4), rng.random()),
        10 => (BG0HOFS + 2 * rng.random_range(0..8), rng.random()),
        // A window register: WIN0H, WIN1H, WIN0V, WIN1V, WININ, WINOUT (0x040-0x04A).
        11 | 12 => (WIN0H + 2 * rng.random_range(0..6), rng.random()),
        // OAM: any halfword of its 1 KB.
        13 | 14 => (0x0700_0000 + 2 * rng.random_range(0..512), rng.random()),
        15 => (MOSAIC, rng.random()),
        // BLDCNT, BLDALPHA, BLDY (0x050-0x054), or green swap.
        16 | 17 => (BLDCNT + 2 * rng.random_range(0..3), rng.random()),
        18 => (GREEN_SWAP, rng.random()),
        _ => {
            let point = rng.random_range(-40 * ONE as i32..=280 * ONE as i32) as u32;
            let register = [BG2X, BG2Y][rng.random_range(0..2)] + 0x10 * rng.random_range(0..2);
            let high = rng.random_range(0..2);
            (register + 2 * high, (point >> (16 * high)) as u16)
        }
    }
}

/// Random writes at random times over two frames: all four combinations draw the same frames
/// as per pixel under scheduling, the reference.
#[test]
fn every_combination_draws_the_same_frames() {
    for seed in 0..8 {
        let mut rng = seeded(seed);
        let mut writes: Vec<(u64, u32, u16)> = (0..400)
            .map(|_| {
                let (addr, value) = random_write(&mut rng);
                (rng.random_range(0..2 * FRAME), addr, value)
            })
            .collect();
        writes.sort();
        let reference = frames_with(Timing::Scheduling, Rendering::PerPixel, &writes, 2);
        assert!(reference[1].pixels().iter().any(|&color| color != reference[1].pixel(0, 0)), "seed {seed}: the writes show");
        for (timing, rendering) in combinations() {
            assert_eq!(frames_with(timing, rendering, &writes, 2), reference, "seed {seed}, {timing:?}, {rendering:?}");
        }
    }
}
