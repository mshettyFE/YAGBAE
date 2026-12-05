//! Mode 3 through `Hardware`, both drivers: each VRAM colour lands on its own pixel, BG2 shows
//! only when enabled and in mode 3, and changes mid-line reach the pixels after them.

use super::super::Rendering;
use super::super::frame::{HEIGHT, WIDTH};
use super::super::test_support::{BACKDROP, DISPCNT, FRAME, LINE, MODE_3, PIXEL, RENDERINGS, SHOW_BG2, VRAM, run_to, write_at};
use crate::hardware::Hardware;
use crate::hardware::clocked::Timing;

const BACKDROP_COLOR: u16 = 0x7C00;

/// A colour for each pixel, different from its neighbours and from the backdrop.
fn pattern(x: usize, y: usize) -> u16 {
    ((x * 7 + y * 131) % 0x7C00) as u16
}

/// Mode 3 hardware, `rendering`, with `pattern` in VRAM, the backdrop set and `DISPCNT` as
/// given, all before the first pixel.
fn mode3(rendering: Rendering, dispcnt: u16) -> Hardware {
    let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            hw.poke(VRAM + 2 * (y * WIDTH + x) as u32, pattern(x, y));
        }
    }
    hw.poke(BACKDROP, BACKDROP_COLOR);
    hw.poke(DISPCNT, dispcnt);
    hw
}

/// Every pixel shows the colour at `VRAM + 2 (240 y + x)`: row by row, 480 bytes a row.
#[test]
fn each_vram_colour_lands_on_its_own_pixel() {
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
        run_to(&mut hw, FRAME);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                assert_eq!(hw.ppu.frame.pixel(x, y), pattern(x, y), "{rendering:?}: ({x}, {y})");
            }
        }
    }
}

/// Bit 15 isn't colour.
#[test]
fn bit_15_is_ignored() {
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
        hw.poke(VRAM, 0x8000_u16 | 0x001F);
        run_to(&mut hw, LINE);
        assert_eq!(hw.ppu.frame.pixel(0, 0), 0x001F, "{rendering:?}");
    }
}

/// BG2 not shown, or shown in a mode that isn't drawn yet (mode 0, with no BG2 of its own
/// drawn so far): the backdrop.
#[test]
fn bg2_hidden_or_not_mode_3_shows_the_backdrop() {
    for rendering in RENDERINGS {
        for dispcnt in [MODE_3, SHOW_BG2] {
            let mut hw = mode3(rendering, dispcnt);
            run_to(&mut hw, FRAME);
            assert!(hw.ppu.frame.pixels().iter().all(|&color| color == BACKDROP_COLOR), "{rendering:?}, DISPCNT {dispcnt:#06x}");
        }
    }
}

/// Showing BG2 partway along a line: the backdrop before, the bitmap from there on.
#[test]
fn showing_bg2_mid_line_splits_the_line() {
    const Y: usize = 9;
    const AT: usize = 100;
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3);
        write_at(&mut hw, Y as u64 * LINE + PIXEL * AT as u64, DISPCNT, MODE_3 | SHOW_BG2);
        run_to(&mut hw, (Y as u64 + 1) * LINE);
        let expected: Vec<u16> = (0..WIDTH).map(|x| if x < AT { BACKDROP_COLOR } else { pattern(x, Y) }).collect();
        assert_eq!(hw.ppu.frame.line(Y), expected, "{rendering:?}");
    }
}

/// A VRAM write partway along a line: a pixel the beam has passed keeps the old colour, one
/// still ahead shows the new one.
#[test]
fn a_vram_write_mid_line_reaches_only_pixels_ahead() {
    const Y: usize = 20;
    const AT: usize = 120;
    const NEW: u16 = 0x03E0;
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
        let t = Y as u64 * LINE + PIXEL * AT as u64;
        write_at(&mut hw, t, VRAM + 2 * (Y * WIDTH + AT - 1) as u32, NEW); // just passed
        write_at(&mut hw, t + 2, VRAM + 2 * (Y * WIDTH + AT + 1) as u32, NEW); // just ahead
        run_to(&mut hw, (Y as u64 + 1) * LINE);
        let line = hw.ppu.frame.line(Y);
        assert_eq!(line[AT - 1..=AT + 1], [pattern(AT - 1, Y), pattern(AT, Y), NEW], "{rendering:?}");
    }
}
