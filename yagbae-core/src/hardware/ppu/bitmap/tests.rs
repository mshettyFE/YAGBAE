//! The bitmap modes through `Hardware`, both drivers. Mode 3 for most of it: BG2 shows only
//! when enabled and in a bitmap mode, changes mid-line reach the pixels after them, and BG2's
//! affine mapping (scrolling, zooming, the outside transparent, the reference points' writes,
//! per-line advance and VBlank reload). Then each mode's picture from a table: every pixel,
//! in the frame selected; and mode 4's index 0 transparent, and mode 5 scrolled.

use super::super::Layer;
use super::super::Rendering;
use super::super::frame::{HEIGHT, WIDTH};
use super::super::test_support::{
    BACKDROP, BG2PA, BG2PB, BG2PC, BG2PD, BG2X, BG2Y, DISPCNT, FRAME, FRAME_1, LINE, MODE_3, MODE_4, MODE_5, ONE, PIXEL, RENDERINGS, SHOW_BG2, VRAM,
    VRAM_FRAME_1, run_to, write_at,
};
use crate::hardware::Hardware;
use crate::hardware::clocked::Timing;

const BACKDROP_COLOR: u16 = 0x7C00;

/// A colour for each pixel, different from its neighbours and from the backdrop.
fn pattern(x: usize, y: usize) -> u16 {
    ((x * 7 + y * 131) % 0x7C00) as u16
}

/// Bitmap-mode hardware, `rendering`, all set before the first pixel: VRAM (and for mode 4
/// the palette) filled by `fill`, the backdrop set, `DISPCNT` as given, and BG2's mapping the
/// identity (`PA` = `PD` = 1.0, as the BIOS leaves them; power-on has 0).
fn bitmap_hw(rendering: Rendering, dispcnt: u16, fill: fn(&mut Hardware)) -> Hardware {
    let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
    fill(&mut hw);
    hw.poke(BACKDROP, BACKDROP_COLOR);
    hw.poke(DISPCNT, dispcnt);
    hw.poke(BG2PA, ONE);
    hw.poke(BG2PD, ONE);
    hw
}

/// Mode 3's bitmap: `pattern`, 240 × 160 colours, 480 bytes a row.
fn fill_mode3(hw: &mut Hardware) {
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            hw.poke(VRAM + 2 * (y * WIDTH + x) as u32, pattern(x, y));
        }
    }
}

/// Mode 3 hardware with `pattern` in VRAM: what most of the tests below draw.
fn mode3(rendering: Rendering, dispcnt: u16) -> Hardware {
    bitmap_hw(rendering, dispcnt, fill_mode3)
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

/// Bit 15 isn't colour.
#[test]
fn bit_15_is_ignored() {
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
        hw.poke(VRAM, 0x8000_u16 | 0x001F);
        run_to(&mut hw, LINE);
        assert_eq!(hw.state.ppu.frame.pixel(0, 0), 0x001F, "{rendering:?}");
    }
}

/// BG2 not shown: the backdrop, whatever the bitmap holds.
#[test]
fn hidden_bg2_shows_the_backdrop() {
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3);
        run_to(&mut hw, FRAME);
        assert!(hw.state.ppu.frame.pixels().iter().all(|&color| color == BACKDROP_COLOR), "{rendering:?}");
    }
}

/// The debug layer toggle hides a background `DISPCNT` still shows: the backdrop where it would
/// have drawn, and the bitmap again once it's unhidden. Only the layer asked for is affected.
#[test]
fn a_debug_hidden_layer_is_skipped() {
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
        hw.set_layer_hidden(Layer::Bg2, true);
        assert!(hw.layer_hidden(Layer::Bg2) && !hw.layer_hidden(Layer::Bg0), "{rendering:?}: only BG2 hidden");
        run_to(&mut hw, FRAME);
        assert!(hw.state.ppu.frame.pixels().iter().all(|&color| color == BACKDROP_COLOR), "{rendering:?}");

        hw.set_layer_hidden(Layer::Bg2, false);
        run_to(&mut hw, FRAME * 2);
        assert_eq!(hw.state.ppu.frame.pixel(0, 0), pattern(0, 0), "{rendering:?}: drawn again once shown");
    }
}

/// Toggling a layer mid-line catches up first: the pixels before the toggle keep the layer, the
/// rest lose it, and the two drivers agree.
#[test]
fn a_mid_line_layer_toggle_keeps_the_prefix() {
    const Y: u64 = 5;
    const AT: usize = 100;
    for rendering in RENDERINGS {
        let mut hw = mode3(rendering, MODE_3 | SHOW_BG2);
        run_to(&mut hw, Y * LINE + PIXEL * AT as u64);
        hw.set_layer_hidden(Layer::Bg2, true);
        run_to(&mut hw, (Y + 1) * LINE);
        let expected: Vec<u16> = (0..WIDTH).map(|x| if x < AT { pattern(x, Y as usize) } else { BACKDROP_COLOR }).collect();
        assert_eq!(hw.state.ppu.frame.line(Y as usize), expected, "{rendering:?}");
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
        assert_eq!(hw.state.ppu.frame.line(Y), expected, "{rendering:?}");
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
        let line = hw.state.ppu.frame.line(Y);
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
            assert_eq!(hw.state.ppu.frame.line(y), expected_line(|x| (x as i32 + 10, y as i32 - 3)), "{rendering:?}: line {y}");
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
            assert_eq!(hw.state.ppu.frame.line(y), expected_line(|x| (x as i32 / 2, y as i32 / 2)), "{rendering:?}: line {y}");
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
        assert_eq!(mirrored.state.ppu.frame.line(4), expected_line(|x| (239 - x as i32, 4)), "{rendering:?}: mirrored");
        let stretched = affine_frame(rendering, |hw| hw.poke(BG2PA, 0u16));
        assert_eq!(stretched.state.ppu.frame.line(4), expected_line(|_| (0, 4)), "{rendering:?}: stretched");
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
            assert_eq!(hw.state.ppu.frame.line(y), expected_line(|x| (y as i32, (y + x) as i32)), "{rendering:?}: line {y}");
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
        assert_eq!(hw.state.ppu.frame.line(Y), expected, "{rendering:?}: line {Y}, split at {AT}");
        assert_eq!(hw.state.ppu.frame.line(Y + 1), expected_line(|x| (x as i32, 1)), "{rendering:?}: the next line advances from it");
        assert_eq!(hw.state.ppu.frame.line(Y - 1), expected_line(|x| (x as i32, Y as i32 - 1)), "{rendering:?}: the line before");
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
        assert_eq!(hw.state.ppu.frame.line(Y), expected_line(|x| (x as i32, Y as i32)), "{rendering:?}");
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
        assert_eq!(hw.state.ppu.frame.line(0), expected_line(|x| (x as i32, 20)), "{rendering:?}: line 0 from BG2Y");
        assert_eq!(hw.state.ppu.frame.line(139), expected_line(|x| (x as i32, 159)), "{rendering:?}: advancing a row a line");
        assert_eq!(hw.state.ppu.frame.line(140), expected_line(|x| (x as i32, 160)), "{rendering:?}: past the bitmap");
    }
}

// Modes 4 and 5.

/// A palette index for each mode 4 pixel: 0 (transparent) every 7th pixel, 1–255 otherwise;
/// `frame` shifts it so the two frames differ.
fn index(x: usize, y: usize, frame: usize) -> u8 {
    let n = x + 3 * y + 50 * frame;
    if n.is_multiple_of(7) { 0 } else { (n % 255 + 1) as u8 }
}

/// Background palette entry `index`'s colour: distinct, and none the backdrop's.
fn palette(index: u8) -> u16 {
    (index as u16 * 97) % 0x7C00
}

/// Mode 4's two frames, `index` in each (240 × 160 bytes, 240 a row), and the background
/// palette `palette` (entry 0 left for the backdrop).
fn fill_mode4(hw: &mut Hardware) {
    for (frame, base) in [VRAM, VRAM_FRAME_1].into_iter().enumerate() {
        for y in 0..HEIGHT {
            // Halfword pokes: VRAM can't take a lone byte (it would be doubled).
            for x in (0..WIDTH).step_by(2) {
                let pair = u16::from_le_bytes([index(x, y, frame), index(x + 1, y, frame)]);
                hw.poke(base + (y * WIDTH + x) as u32, pair);
            }
        }
    }
    for i in 1..=255 {
        hw.poke(BACKDROP + 2 * i as u32, palette(i));
    }
}

/// Index 0 is transparent, not palette entry 0's colour. On screen the two look the same
/// while BG2 is the only layer (palette entry 0 is the backdrop), so this asks the layer
/// directly: a pixel with index 0 gives no colour at all.
#[test]
fn mode_4_index_0_is_transparent() {
    let hw = bitmap_hw(Rendering::CatchUp, MODE_4 | SHOW_BG2, fill_mode4);
    let identity = hw.state.ppu.lcd.affine_line(super::super::registers::AFFINE_BG2);
    let (zero, nonzero) = (0, 1); // line 0: index(0, 0, 0) is 0, index(1, 0, 0) isn't
    assert_eq!((index(zero, 0, 0), index(nonzero, 0, 0) != 0), (0, true));
    assert_eq!(hw.state.ppu.bitmap_pixel(super::MODE_4, false, &identity, zero), None);
    assert_eq!(hw.state.ppu.bitmap_pixel(super::MODE_4, false, &identity, nonzero), Some(palette(index(nonzero, 0, 0))));
}

/// A mode 5 colour for each pixel of each frame.
fn pattern5(x: usize, y: usize, frame: usize) -> u16 {
    ((x * 5 + y * 211 + frame * 1000) % 0x7C00) as u16
}

/// Mode 5's bitmap size, written out: 160 × 128.
const MODE5_WIDTH: usize = 160;
const MODE5_HEIGHT: usize = 128;

/// Mode 5's two frames, `pattern5` in each (160 × 128 colours, 320 bytes a row).
fn fill_mode5(hw: &mut Hardware) {
    for (frame, base) in [VRAM, VRAM_FRAME_1].into_iter().enumerate() {
        for y in 0..MODE5_HEIGHT {
            for x in 0..MODE5_WIDTH {
                hw.poke(base + 2 * (y * MODE5_WIDTH + x) as u32, pattern5(x, y, frame));
            }
        }
    }
}

/// Mode 5 goes through BG2's affine line like mode 3: scrolled 100 right, only its last 60
/// columns show.
#[test]
fn mode_5_scrolls() {
    for rendering in RENDERINGS {
        let mut hw = bitmap_hw(rendering, MODE_5 | SHOW_BG2, fill_mode5);
        hw.poke(BG2X, reference(100));
        run_to(&mut hw, FRAME);
        let expected: Vec<u16> = (0..WIDTH).map(|x| if x + 100 < MODE5_WIDTH { pattern5(x + 100, 10, 0) } else { BACKDROP_COLOR }).collect();
        assert_eq!(hw.state.ppu.frame.line(10), expected, "{rendering:?}");
    }
}

/// One bitmap mode, as the table test sees it: how VRAM is filled, and the colour each screen
/// pixel should show from frame 0 or 1. Written out from GBATEK's layouts, not from
/// `bitmap.rs`'s table, so the two check each other.
struct Case {
    name: &'static str,
    mode: u16,
    fill: fn(&mut Hardware),
    /// Whether the frame select shows frame 1 (mode 3 has one frame, and ignores it).
    two_frames: bool,
    expected: fn(usize, usize, usize) -> u16,
}

const CASES: [Case; 3] = [
    Case { name: "mode 3", mode: MODE_3, fill: fill_mode3, two_frames: false, expected: |x, y, _| pattern(x, y) },
    Case {
        name: "mode 4",
        mode: MODE_4,
        fill: fill_mode4,
        two_frames: true,
        // Index 0 shows what's behind: the backdrop.
        expected: |x, y, frame| match index(x, y, frame) {
            0 => BACKDROP_COLOR,
            i => palette(i),
        },
    },
    Case {
        name: "mode 5",
        mode: MODE_5,
        fill: fill_mode5,
        two_frames: true,
        expected: |x, y, frame| if x < MODE5_WIDTH && y < MODE5_HEIGHT { pattern5(x, y, frame) } else { BACKDROP_COLOR },
    },
];

/// Every bitmap mode, with the frame select off and on, both renderings: every pixel of the
/// frame shows what that mode puts there, from the frame selected (where it has two).
#[test]
fn each_mode_draws_its_bitmap_from_the_selected_frame() {
    for rendering in RENDERINGS {
        for case in &CASES {
            for select in [0, FRAME_1] {
                let mut hw = bitmap_hw(rendering, case.mode | SHOW_BG2 | select, case.fill);
                run_to(&mut hw, FRAME);
                let frame = usize::from(case.two_frames && select != 0);
                for y in 0..HEIGHT {
                    let expected: Vec<u16> = (0..WIDTH).map(|x| (case.expected)(x, y, frame)).collect();
                    assert_eq!(hw.state.ppu.frame.line(y), expected, "{rendering:?}, {}, frame select {}, line {y}", case.name, select != 0);
                }
            }
        }
    }
}
