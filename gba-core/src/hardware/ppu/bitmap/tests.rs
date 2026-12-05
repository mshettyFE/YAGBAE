//! Mode 3 through `Hardware`, both drivers: each VRAM colour lands on its own pixel, BG2 shows
//! only when enabled and in mode 3, changes mid-line reach the pixels after them, and BG2's
//! affine mapping: scrolling, zooming, the outside transparent, the reference points' writes,
//! per-line advance and VBlank reload.

use super::super::Rendering;
use super::super::frame::{HEIGHT, WIDTH};
use super::super::test_support::{BACKDROP, BG2PA, BG2PB, BG2PC, BG2PD, BG2X, BG2Y, DISPCNT, FRAME, LINE, MODE_3, ONE, PIXEL, RENDERINGS, SHOW_BG2, VRAM, run_to, write_at};
use crate::hardware::Hardware;
use crate::hardware::clocked::Timing;

const BACKDROP_COLOR: u16 = 0x7C00;

/// A colour for each pixel, different from its neighbours and from the backdrop.
fn pattern(x: usize, y: usize) -> u16 {
    ((x * 7 + y * 131) % 0x7C00) as u16
}

/// Mode 3 hardware, `rendering`, with `pattern` in VRAM, the backdrop set, `DISPCNT` as given
/// and BG2's mapping the identity (`PA` = `PD` = 1.0, as the BIOS leaves them; power-on has
/// 0), all before the first pixel.
fn mode3(rendering: Rendering, dispcnt: u16) -> Hardware {
    let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            hw.poke(VRAM + 2 * (y * WIDTH + x) as u32, pattern(x, y));
        }
    }
    hw.poke(BACKDROP, BACKDROP_COLOR);
    hw.poke(DISPCNT, dispcnt);
    hw.poke(BG2PA, ONE);
    hw.poke(BG2PD, ONE);
    hw
}

/// A whole-pixel reference point, as a 32-bit write (both halves at once).
fn reference(pixels: i32) -> u32 {
    (pixels << 8) as u32
}

/// The frame's line `y` as expected when it shows bitmap pixel `map(x)` at each screen pixel
/// `x`, the backdrop where that's outside the bitmap.
fn expected_line(map: impl Fn(usize) -> (i32, i32)) -> Vec<u16> {
    (0..WIDTH)
        .map(|x| {
            let (bx, by) = map(x);
            if (0..WIDTH as i32).contains(&bx) && (0..HEIGHT as i32).contains(&by) { pattern(bx as usize, by as usize) } else { BACKDROP_COLOR }
        })
        .collect()
}

/// A mode 3 frame with BG2 shown, after `setup` (pokes, before the first pixel).
fn affine_frame(rendering: Rendering, setup: impl Fn(&mut Hardware)) -> Hardware {
    let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
    setup(&mut hw);
    run_to(&mut hw, FRAME);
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

/// `BG2X` = 10, `BG2Y` = -3: the bitmap moves left and down; past its edges, the backdrop.
#[test]
fn the_reference_point_scrolls() {
    for rendering in RENDERINGS {
        let hw = affine_frame(rendering, |hw| {
            hw.poke(BG2X, reference(10));
            hw.poke(BG2Y, reference(-3));
        });
        for y in [0, 2, 3, 100, 159] {
            assert_eq!(hw.ppu.frame.line(y), expected_line(|x| (x as i32 + 10, y as i32 - 3)), "{rendering:?}: line {y}");
        }
    }
}

/// `PA` = 0.5, `PD` = 0.5: each bitmap pixel covers 2 × 2 screen pixels.
#[test]
fn half_steps_zoom_in() {
    for rendering in RENDERINGS {
        let hw = affine_frame(rendering, |hw| {
            hw.poke(BG2PA, ONE / 2);
            hw.poke(BG2PD, ONE / 2);
        });
        for y in [0, 1, 2, 77, 159] {
            assert_eq!(hw.ppu.frame.line(y), expected_line(|x| (x as i32 / 2, y as i32 / 2)), "{rendering:?}: line {y}");
        }
    }
}

/// `PA` = -1.0 from `BG2X` = 239: the line mirrored. `PA` = 0: one bitmap pixel stretched
/// across the line.
#[test]
fn negative_and_zero_steps() {
    for rendering in RENDERINGS {
        let mirrored = affine_frame(rendering, |hw| {
            hw.poke(BG2PA, (-(ONE as i16)) as u16);
            hw.poke(BG2X, reference(239));
        });
        assert_eq!(mirrored.ppu.frame.line(4), expected_line(|x| (239 - x as i32, 4)), "{rendering:?}: mirrored");
        let stretched = affine_frame(rendering, |hw| hw.poke(BG2PA, 0u16));
        assert_eq!(stretched.ppu.frame.line(4), expected_line(|_| (0, 4)), "{rendering:?}: stretched");
    }
}

/// `PB` moves each line's origin across, `PC` makes each line run down the bitmap: with
/// `PA` = 0, `PB` = 1, `PC` = 1, `PD` = 1, screen pixel x of line y shows bitmap (y, y + x),
/// the picture turned on its side and slanted.
#[test]
fn pb_and_pc_turn_the_picture() {
    for rendering in RENDERINGS {
        let hw = affine_frame(rendering, |hw| {
            hw.poke(BG2PA, 0u16);
            hw.poke(BG2PB, ONE);
            hw.poke(BG2PC, ONE);
        });
        for y in [0, 1, 50, 159] {
            assert_eq!(hw.ppu.frame.line(y), expected_line(|x| (y as i32, (y + x) as i32)), "{rendering:?}: line {y}");
        }
    }
}

/// A reference point written mid-frame is the origin of the current line from then on
/// (GBATEK: "in the current frame, the new value specifies the origin of the <current>
/// scanline"), here from pixel 100 of line 50; later lines advance from it.
#[test]
fn a_reference_written_mid_frame_starts_from_the_current_line() {
    const Y: usize = 50;
    const AT: usize = 100;
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
        write_at(&mut hw, Y as u64 * LINE + PIXEL * AT as u64, BG2Y, 0);
        run_to(&mut hw, FRAME);
        let expected: Vec<u16> = (0..WIDTH).map(|x| if x < AT { pattern(x, Y) } else { pattern(x, 0) }).collect();
        assert_eq!(hw.ppu.frame.line(Y), expected, "{rendering:?}: line {Y}, split at {AT}");
        assert_eq!(hw.ppu.frame.line(Y + 1), expected_line(|x| (x as i32, 1)), "{rendering:?}: the next line advances from it");
        assert_eq!(hw.ppu.frame.line(Y - 1), expected_line(|x| (x as i32, Y as i32 - 1)), "{rendering:?}: the line before");
    }
}

/// Writing one coordinate leaves the other's advanced value alone: `BG2X` rewritten on line
/// 30 doesn't send y back to `BG2Y`.
#[test]
fn writing_x_keeps_the_advanced_y() {
    const Y: usize = 30;
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
        write_at(&mut hw, Y as u64 * LINE, BG2X, 0);
        run_to(&mut hw, FRAME);
        assert_eq!(hw.ppu.frame.line(Y), expected_line(|x| (x as i32, Y as i32)), "{rendering:?}");
    }
}

/// At VBlank the internal points start over from the registers: a frame that moved them
/// mid-way still starts the next frame from `BG2Y`.
#[test]
fn vblank_reloads_from_the_registers() {
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
        hw.poke(BG2Y, reference(20));
        // The low half alone (20.0 fits in it): the internal point restarts at line 10.
        write_at(&mut hw, 10 * LINE + 2, BG2Y, reference(20) as u16);
        run_to(&mut hw, 2 * FRAME);
        assert_eq!(hw.ppu.frame.line(0), expected_line(|x| (x as i32, 20)), "{rendering:?}: line 0 from BG2Y");
        assert_eq!(hw.ppu.frame.line(139), expected_line(|x| (x as i32, 159)), "{rendering:?}: advancing a row a line");
        assert_eq!(hw.ppu.frame.line(140), expected_line(|x| (x as i32, 160)), "{rendering:?}: past the bitmap");
    }
}
