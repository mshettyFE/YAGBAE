//! OAM decoding and the line's queue, on plain values.

use super::*;

/// Attribute 0 bits: affine (8), bit 9, mosaic (12), 256 colours (13).
const AFFINE_ON: u16 = 1 << 8;
const BIT_9: u16 = 1 << 9;

/// A sprite at `y`, `x`, square of side 8 << `size` (shape 0), normal, 16 colours.
fn square(y: u16, x: u16, size: u16) -> Sprite {
    Sprite::new(y, x & 0x1FF | size << 14, 0)
}

/// An affine square, double size or not.
fn affine_square(y: u16, x: u16, size: u16, double_size: bool) -> Sprite {
    Sprite::new(y | AFFINE_ON | if double_size { BIT_9 } else { 0 }, x & 0x1FF | size << 14, 0)
}

/// A disabled sprite: not affine, bit 9.
fn disabled() -> Sprite {
    Sprite::new(BIT_9, 0, 0)
}

#[test]
fn every_field_of_a_regular_sprite() {
    // Attribute 0: Y 0x50, mode 1 (0x0400), mosaic (0x1000), 256 colours (0x2000), shape 1
    // wide (0x4000). Attribute 1: X 0x1F0 (496, so -16), horizontal flip (0x1000), size 2
    // (0x8000). Attribute 2: tile 0x2A5, priority 2 (0x0800), palette 11 (0xB000).
    let sprite = Sprite::new(0x7450, 0x91F0, 0xBAA5);
    assert_eq!(
        sprite,
        Sprite {
            y: 0x50,
            x: -16,
            transform: Transform::Flips { horizontal: true, vertical: false },
            disabled: false,
            mode: Mode::SemiTransparent,
            mosaic: true,
            colors: TileColors::TwoFiftySix,
            size: Some((32, 16)),
            tile: 0x2A5,
            priority: 2,
            palette: 11,
        }
    );
}

/// Affine: bits 9–13 of attribute 1 are the parameter group (not the flips), bit 9 of
/// attribute 0 double size (not disabled).
#[test]
fn an_affine_sprite() {
    // Attribute 1: group 21 (0b10101 << 9 = 0x2A00; bits 12 and 13 among them), X 5, size 3.
    let sprite = Sprite::new(AFFINE_ON | BIT_9, 0x2A00 | 5 | 3 << 14, 0);
    assert_eq!(sprite.transform, Transform::Affine { group: 21, double_size: true });
    assert!(!sprite.disabled);
    assert_eq!((sprite.size, sprite.bounds()), (Some((64, 64)), Some((128, 128))));
}

#[test]
fn bit_9_disables_a_regular_sprite() {
    assert!(disabled().disabled);
    assert!(!disabled().shown());
}

/// GBATEK's table: square, wide, tall at sizes 0–3; shape 3 is prohibited.
#[test]
fn the_size_table() {
    let size = |shape: u16, size: u16| Sprite::new(shape << 14, size << 14, 0).size;
    let all: Vec<_> = (0..3).flat_map(|shape| (0..4).map(move |n| size(shape, n).unwrap())).collect();
    assert_eq!(
        all,
        [(8, 8), (16, 16), (32, 32), (64, 64), (16, 8), (32, 8), (32, 16), (64, 32), (8, 16), (8, 32), (16, 32), (32, 64)]
    );
    assert_eq!(size(3, 0), None);
    assert!(!Sprite::new(3 << 14, 0, 0).shown());
}

#[test]
fn x_is_9_bits_with_a_sign() {
    assert_eq!([square(0, 0, 0).x, square(0, 255, 0).x, square(0, 256, 0).x, square(0, 511, 0).x], [0, 255, -256, -1]);
}

#[test]
fn the_lines_a_sprite_covers() {
    let small = square(10, 0, 0); // 8 high: lines 10–17
    assert_eq!([small.covers_line(9), small.covers_line(10), small.covers_line(17), small.covers_line(18)], [false, true, true, false]);
    let tall = square(100, 0, 3); // 64 high: lines 100–163
    assert!(tall.covers_line(159));
    // Ends exactly at 256: stays at the bottom.
    let to_the_end = square(192, 0, 3);
    assert_eq!([to_the_end.covers_line(255), to_the_end.covers_line(0)], [true, false]);
}

/// Past 256, a sprite starts above the screen instead: Y 250, 16 high, covers lines 0–9.
#[test]
fn a_sprite_past_256_starts_above_the_screen() {
    let wrapped = square(250, 0, 1);
    assert_eq!([wrapped.covers_line(0), wrapped.covers_line(9), wrapped.covers_line(10), wrapped.covers_line(250)], [true, true, false, false]);
    // GBATEK's case: 128 high (64, double size) at Y 200 shows at the top (to line 71), not at
    // the bottom.
    let large = affine_square(200, 0, 3, true);
    assert_eq!([large.covers_line(0), large.covers_line(71), large.covers_line(72), large.covers_line(200)], [true, true, false, false]);
}

/// Width cycles; affine 10 + 2 · width, the doubled width for double size.
#[test]
fn costs() {
    assert_eq!(square(0, 0, 0).cost(), 8);
    assert_eq!(Sprite::new(1 << 14, 3 << 14, 0).cost(), 64, "64 × 32 wide");
    assert_eq!(affine_square(0, 0, 2, false).cost(), 10 + 2 * 32);
    assert_eq!(affine_square(0, 0, 2, true).cost(), 10 + 2 * 64);
    assert_eq!(square(0, 0x1C4, 3).cost(), square(0, 0, 3).cost(), "half off screen (X -60) costs the same");
}

#[test]
fn the_budget() {
    assert_eq!([line_budget(false), line_budget(true)], [1210, 954]);
}

/// OAM with every sprite disabled, then `place`d ones.
fn oam(place: &[(usize, Sprite)]) -> [Sprite; SPRITES] {
    let mut sprites = [disabled(); SPRITES];
    for &(index, sprite) in place {
        sprites[index] = sprite;
    }
    sprites
}

/// The queue is the line's sprites in OAM order; off the line, skipped.
#[test]
fn the_queue_is_in_oam_order() {
    let sprites = oam(&[(7, square(20, 0, 0)), (1, square(20, 50, 0)), (3, square(18, 100, 0)), (5, square(40, 0, 0))]);
    assert_eq!(line_sprites(&sprites, 22, 1210).as_slice(), [1, 3, 7]);
}

/// Four affine 64 × 64 double-size sprites (266 cycles each, 1064) fit 1210 but not a fifth;
/// the walk stops there, so a cheap sprite later in OAM isn't drawn. With 954, three.
#[test]
fn the_budget_runs_out_in_oam_order() {
    let parked = affine_square(0, 240, 3, true); // off screen to the right, still on line 0
    let sprites = oam(&[(0, parked), (1, parked), (2, parked), (3, parked), (4, parked), (10, square(0, 0, 0))]);
    assert_eq!(line_sprites(&sprites, 0, line_budget(false)).as_slice(), [0, 1, 2, 3]);
    assert_eq!(line_sprites(&sprites, 0, line_budget(true)).as_slice(), [0, 1, 2]);
    // The same parked sprites at 8 × 8 (double size: 16 wide, 42 cycles) leave room.
    let small = affine_square(0, 240, 0, true);
    let sprites = oam(&[(0, small), (1, small), (2, small), (3, small), (4, small), (10, square(0, 0, 0))]);
    assert_eq!(line_sprites(&sprites, 0, line_budget(false)).as_slice(), [0, 1, 2, 3, 4, 10]);
}

/// Disabled sprites and sprites off the line cost nothing (*verify*): 120 large ones of each
/// before a sprite at index 127 don't keep it off.
#[test]
fn sprites_not_drawn_cost_nothing() {
    let mut sprites = oam(&[(127, square(0, 0, 0))]);
    for (index, sprite) in sprites.iter_mut().enumerate().take(120) {
        *sprite = if index % 2 == 0 { Sprite::new(BIT_9, 3 << 14, 0) } else { square(100, 0, 3) };
    }
    assert_eq!(line_sprites(&sprites, 0, line_budget(true)).as_slice(), [127]);
}

// The affine mapping, on plain values: an 8 × 8 sprite unless said otherwise. 1.0 is 0x100.

const ONE: i32 = 0x100;
const IDENTITY: [i32; 4] = [ONE, 0, 0, ONE];

/// Every box pixel of an 8 × 8 sprite, sampled through `matrix` in a `bounds` box.
fn sampled(bounds: (usize, usize), matrix: [i32; 4]) -> Vec<Option<(usize, usize)>> {
    (0..bounds.1).flat_map(|iy| (0..bounds.0).map(move |ix| affine_source((ix, iy), (8, 8), bounds, matrix))).collect()
}

#[test]
fn the_identity_samples_each_pixel_itself() {
    let expected: Vec<_> = (0..8).flat_map(|iy| (0..8).map(move |ix| Some((ix, iy)))).collect();
    assert_eq!(sampled((8, 8), IDENTITY), expected);
    // Not square: 16 × 8.
    assert_eq!(affine_source((13, 6), (16, 8), (16, 8), IDENTITY), Some((13, 6)));
}

/// Double size: the 16 × 16 box's centre is the sprite's, so the sprite sits 4 in, the rest
/// transparent.
#[test]
fn double_size_centres_the_sprite_in_its_box() {
    let at = |ix, iy| affine_source((ix, iy), (8, 8), (16, 16), IDENTITY);
    assert_eq!([at(4, 4), at(11, 11), at(3, 4), at(12, 4), at(4, 12)], [Some((0, 0)), Some((7, 7)), None, None, None]);
}

/// PA = PD = 0.5 zooms in about the centre: across a row, dx -4..3 gives tx = floor(dx / 2) + 4,
/// columns 2, 2, 3, 3, 4, 4, 5, 5.
#[test]
fn half_steps_zoom_in_about_the_centre() {
    let row: Vec<_> = (0..8).map(|ix| affine_source((ix, 4), (8, 8), (8, 8), [ONE / 2, 0, 0, ONE / 2]).unwrap().0).collect();
    assert_eq!(row, [2, 2, 3, 3, 4, 4, 5, 5]);
}

/// A quarter turn, PA 0, PB 1, PC -1, PD 0: tx = dy + 4 = iy, ty = -dx + 4 = 8 - ix. Column 0
/// samples ty 8, outside: transparent.
#[test]
fn a_quarter_turn() {
    let quarter = [0, ONE, -ONE, 0];
    let at = |ix, iy| affine_source((ix, iy), (8, 8), (8, 8), quarter);
    assert_eq!([at(1, 0), at(7, 5), at(0, 3)], [Some((0, 7)), Some((5, 1)), None]);
}

/// PA -1: mirrored about the centre, tx = 8 - ix, so column 0 is outside and column 1 shows 7.
#[test]
fn a_mirror_about_the_centre() {
    let at = |ix| affine_source((ix, 2), (8, 8), (8, 8), [-ONE, 0, 0, ONE]);
    assert_eq!([at(0), at(1), at(7)], [None, Some((7, 2)), Some((1, 2))]);
}

/// Sprites through `Hardware`, both renderings: placed, flipped, their tiles in both mappings
/// and colour depths, against backgrounds by priority, against each other by index (the
/// "hole"), the OBJ window, OBJ hidden, the line-ahead timing, clipping and wrapping, and the
/// bitmap modes' tile limit. OAM starts with every sprite disabled. Expected pictures worked
/// out from GBATEK's layouts in the helpers here.
mod drawing {
    use crate::hardware::Hardware;
    use crate::hardware::clocked::Timing;
    use crate::hardware::ppu::Rendering;
    use crate::hardware::ppu::frame::{HEIGHT, WIDTH};
    use crate::hardware::ppu::test_support::{
        BACKDROP, BG0CNT, DISPCNT, FRAME, LINE, MODE_0, MODE_3, OBJWIN_ON, PIXEL, RENDERINGS, SHOW_BG0, VRAM, WINOUT, run_to, write_at,
    };

    const OAM: u32 = 0x0700_0000;
    const OBJ_TILES: u32 = VRAM + 0x1_0000;
    const OBJ_PALETTE: u32 = BACKDROP + 0x200;
    const BACKDROP_COLOR: u16 = 0x7C00;
    const BG0_COLOR: u16 = 0x7FFF;
    /// `DISPCNT`: OBJ shown (bit 12), one-dimensional mapping (bit 6), HBlank free (bit 5).
    const SHOW_OBJ: u16 = 1 << 12;
    const ONE_DIMENSIONAL: u16 = 1 << 6;
    const HBLANK_FREE: u16 = 1 << 5;
    /// Attribute 0: disabled (bit 9), semi-transparent / OBJ window modes (bits 10–11), 256
    /// colours (bit 13). Attribute 1: horizontal and vertical flips (bits 12, 13), size (14–15).
    const DISABLED: u16 = 1 << 9;
    const OBJ_WINDOW_MODE: u16 = 2 << 10;
    const COLORS_256: u16 = 1 << 13;
    const H_FLIP: u16 = 1 << 12;
    const V_FLIP: u16 = 1 << 13;
    const SIZE_1: u16 = 1 << 14;

    /// OBJ palette entry `entry`'s colour: distinct, never the backdrop's or BG0's.
    fn color(entry: usize) -> u16 {
        (entry * 53 % 0x7BFF + 1) as u16
    }

    /// Tile 1's 4-bit indices: 1–15, never 0.
    fn index1(x: usize, y: usize) -> u8 {
        ((x + 3 * y) % 15 + 1) as u8
    }

    /// Write 4-bit OBJ tile `number` (32 bytes, 4 a row, the left pixel low).
    fn write_tile4(hw: &mut Hardware, number: u32, index: impl Fn(usize, usize) -> u8) {
        for y in 0..8 {
            for x in (0..8).step_by(4) {
                let byte = |x: usize| index(x, y) | index(x + 1, y) << 4;
                hw.poke(OBJ_TILES + number * 32 + (y * 4 + x / 2) as u32, u16::from_le_bytes([byte(x), byte(x + 2)]));
            }
        }
    }

    /// Set OAM entry `index`'s three attributes.
    fn set_sprite(hw: &mut Hardware, index: u32, attributes: [u16; 3]) {
        for (n, attribute) in attributes.into_iter().enumerate() {
            hw.poke(OAM + index * 8 + 2 * n as u32, attribute);
        }
    }

    /// Mode 0 with OBJ and `dispcnt`, the OBJ palette, tile 1, every sprite disabled, then
    /// `setup`; not run yet.
    fn sprite_hw(rendering: Rendering, dispcnt: u16, setup: impl Fn(&mut Hardware)) -> Hardware {
        let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
        hw.poke(BACKDROP, BACKDROP_COLOR);
        for entry in 1..256 {
            hw.poke(OBJ_PALETTE + 2 * entry as u32, color(entry));
        }
        write_tile4(&mut hw, 1, index1);
        for index in 0..128 {
            set_sprite(&mut hw, index, [DISABLED, 0, 0]);
        }
        hw.poke(DISPCNT, MODE_0 | SHOW_OBJ | dispcnt);
        setup(&mut hw);
        hw
    }

    /// `sprite_hw`, run to the end of the second frame (the first's line 0 has no sprites:
    /// they're drawn a line ahead).
    fn sprite_frame(rendering: Rendering, dispcnt: u16, setup: impl Fn(&mut Hardware)) -> Hardware {
        let mut hw = sprite_hw(rendering, dispcnt, setup);
        run_to(&mut hw, 2 * FRAME);
        hw
    }

    /// BG0 flat in palette entry 1 everywhere, at `priority`: tile 0 at character base 1, all
    /// index 1; map at screen base 24, all zeros.
    fn flat_bg0(hw: &mut Hardware, priority: u16) {
        hw.poke(BACKDROP + 2, BG0_COLOR);
        for offset in (0..32).step_by(2) {
            hw.poke(VRAM + 0x4000 + offset, 0x1111u16);
        }
        hw.poke(BG0CNT, priority | 1 << 2 | 24 << 8);
    }

    fn assert_screen(hw: &Hardware, what: &str, pixel: impl Fn(usize, usize) -> u16) {
        for y in 0..HEIGHT {
            let expected: Vec<u16> = (0..WIDTH).map(|x| pixel(x, y)).collect();
            assert_eq!(hw.state.ppu.frame.line(y), expected, "{what}: line {y}");
        }
    }

    /// Sprite pixel (x, y) of an 8 × 8 tile-1 sprite at `at`, palette `palette`, flipped or not,
    /// or `None` outside it.
    fn tile1_at(at: (usize, usize), palette: usize, flips: (bool, bool), x: usize, y: usize) -> Option<u16> {
        let (col, row) = (x.checked_sub(at.0).filter(|&c| c < 8)?, y.checked_sub(at.1).filter(|&r| r < 8)?);
        let (col, row) = (if flips.0 { 7 - col } else { col }, if flips.1 { 7 - row } else { row });
        Some(color(palette * 16 + index1(col, row) as usize))
    }

    /// An 8 × 8 sprite at (50, 20), palette 2: there, and nowhere else.
    #[test]
    fn a_sprite_shows_where_it_is() {
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, 0, |hw| set_sprite(hw, 0, [20, 50, 1 | 2 << 12]));
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| tile1_at((50, 20), 2, (false, false), x, y).unwrap_or(BACKDROP_COLOR));
        }
    }

    /// Four sprites in a row: as is, mirrored across, mirrored down, both.
    #[test]
    fn flips_mirror_the_sprite() {
        let flips = [(false, false), (true, false), (false, true), (true, true)];
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, 0, |hw| {
                for (i, (h, v)) in flips.into_iter().enumerate() {
                    let attribute_1 = 10 + 10 * i as u16 | if h { H_FLIP } else { 0 } | if v { V_FLIP } else { 0 };
                    set_sprite(hw, i as u32, [30, attribute_1, 1]);
                }
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                (0..4).find_map(|i| tile1_at((10 + 10 * i, 30), 0, flips[i], x, y)).unwrap_or(BACKDROP_COLOR)
            });
        }
    }

    /// A 16 × 16 sprite from tile 4: two-dimensional, its tiles 4, 5 above 36, 37 (a 32-tile
    /// sheet row on); one-dimensional, 4, 5 above 6, 7. Each tile one flat index of its own.
    #[test]
    fn larger_sprites_in_both_mappings() {
        const FLAT: [(u32, u8); 6] = [(4, 1), (5, 2), (6, 3), (7, 4), (36, 5), (37, 6)];
        let flat_index = |number: u32| FLAT.iter().find(|&&(n, _)| n == number).unwrap().1 as usize;
        for rendering in RENDERINGS {
            for (dispcnt, tiles) in [(0, [4, 5, 36, 37]), (ONE_DIMENSIONAL, [4, 5, 6, 7])] {
                let hw = sprite_frame(rendering, dispcnt, |hw| {
                    for (number, index) in FLAT {
                        write_tile4(hw, number, |_, _| index);
                    }
                    set_sprite(hw, 0, [40, 60 | SIZE_1, 4]);
                });
                assert_screen(&hw, &format!("{rendering:?}, DISPCNT {dispcnt:#x}"), |x, y| {
                    let (Some(col), Some(row)) = (x.checked_sub(60).filter(|&c| c < 16), y.checked_sub(40).filter(|&r| r < 16)) else {
                        return BACKDROP_COLOR;
                    };
                    color(flat_index(tiles[row / 8 * 2 + col / 8]))
                });
            }
        }
    }

    /// 256 colours: 64 bytes a tile (two tile numbers), a byte a pixel, the index the OBJ
    /// palette entry itself. Tile number 2.
    #[test]
    fn two_fifty_six_colours() {
        let index8 = |x: usize, y: usize| (y * 8 + x) * 3 + 1;
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, 0, |hw| {
                for y in 0..8 {
                    for x in (0..8).step_by(2) {
                        hw.poke(OBJ_TILES + 2 * 32 + (y * 8 + x) as u32, u16::from_le_bytes([index8(x, y) as u8, index8(x + 1, y) as u8]));
                    }
                }
                set_sprite(hw, 0, [70, 100, 2 | 9 << 12]);
                hw.poke(OAM, 70 | COLORS_256);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                if (100..108).contains(&x) && (70..78).contains(&y) { color(index8(x - 100, y - 70)) } else { BACKDROP_COLOR }
            });
        }
    }

    /// Against a background: a sprite at the background's priority is in front; a worse one
    /// behind.
    #[test]
    fn priority_against_a_background() {
        for rendering in RENDERINGS {
            for (sprite_priority, sprite_in_front) in [(1u16, true), (2, false)] {
                let hw = sprite_frame(rendering, SHOW_BG0, |hw| {
                    flat_bg0(hw, 1);
                    set_sprite(hw, 0, [20, 50, 1 | sprite_priority << 10]);
                });
                assert_screen(&hw, &format!("{rendering:?}, sprite priority {sprite_priority}"), |x, y| match tile1_at((50, 20), 0, (false, false), x, y) {
                    Some(sprite) if sprite_in_front => sprite,
                    _ => BG0_COLOR,
                });
            }
        }
    }

    /// Between sprites the lower index wins where both are opaque, whatever the priorities;
    /// with a background at priority 1 that makes the "hole": sprite 0 (priority 3) takes the
    /// overlap from sprite 1 (priority 0), then loses to the background, so the background
    /// shows through sprite 1 there. Sprite 0's transparent pixels let sprite 1 through.
    #[test]
    fn the_lower_index_wins_and_the_hole() {
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, SHOW_BG0, |hw| {
                flat_bg0(hw, 1);
                write_tile4(hw, 2, |x, y| if (x + y) % 2 == 0 { 0 } else { 5 }); // checkerboard
                set_sprite(hw, 0, [20, 54, 2 | 3 << 10 | 1 << 12]); // tile 2, priority 3, palette 1
                set_sprite(hw, 1, [20, 50, 1 | 2 << 12]); // tile 1, priority 0, palette 2
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                let sprite_1 = tile1_at((50, 20), 2, (false, false), x, y);
                let sprite_0_opaque = (54..62).contains(&x) && (20..28).contains(&y) && (x - 54 + y - 20) % 2 == 1;
                match (sprite_0_opaque, sprite_1) {
                    (true, _) => BG0_COLOR, // sprite 0 wins the sprite stage, loses to BG0
                    (false, Some(sprite)) => sprite,
                    (false, None) => BG0_COLOR,
                }
            });
        }
    }

    /// An OBJ window sprite isn't drawn; its opaque pixels are the OBJ window, which here
    /// allows nothing (the backdrop), while outside allows BG0.
    #[test]
    fn the_obj_window() {
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, SHOW_BG0 | OBJWIN_ON, |hw| {
                flat_bg0(hw, 0);
                hw.poke(WINOUT, 1u16); // outside: BG0; OBJ window: nothing
                set_sprite(hw, 0, [40, 80, 1]);
                hw.poke(OAM, 40 | OBJ_WINDOW_MODE);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| if (80..88).contains(&x) && (40..48).contains(&y) { BACKDROP_COLOR } else { BG0_COLOR });
        }
    }

    /// OBJ hidden in `DISPCNT`: no sprites, and no OBJ window either ("Both DISPCNT Bits 12
    /// and 15 must be set").
    #[test]
    fn obj_hidden_shows_no_sprites_and_no_obj_window() {
        for rendering in RENDERINGS {
            let mut hw = sprite_hw(rendering, SHOW_BG0 | OBJWIN_ON, |hw| {
                flat_bg0(hw, 0);
                hw.poke(WINOUT, 1u16 | 0 << 8); // outside: BG0; OBJ window: nothing
                set_sprite(hw, 0, [40, 80, 1]); // a normal sprite
                set_sprite(hw, 1, [40 | OBJ_WINDOW_MODE, 120, 1]); // and a window one
            });
            hw.poke(DISPCNT, MODE_0 | SHOW_BG0 | OBJWIN_ON); // OBJ off
            run_to(&mut hw, 2 * FRAME);
            assert_screen(&hw, &format!("{rendering:?}"), |_, _| BG0_COLOR);
        }
    }

    /// A line ahead: the buffer for line N is drawn at the end of line N - 1, so moving a
    /// sprite partway along line 30 changes it from line 31 on. With `DISPCNT` bit 5 it's
    /// drawn at line N - 1's HBlank start, so a move during line 30's HBlank shows from line
    /// 32, and one before it from line 31. The sprite: 16 tall from line 25, moved from x 50 to
    /// x 120.
    #[test]
    fn sprites_are_drawn_a_line_ahead() {
        let at = |line: u64, dot: u64| FRAME + line * LINE + dot;
        for rendering in RENDERINGS {
            for (dispcnt, moved_at, first_moved_line) in [(0, at(30, PIXEL * 100), 31), (HBLANK_FREE, at(30, 1000), 32), (HBLANK_FREE, at(30, PIXEL * 100), 31)] {
                let mut hw = sprite_hw(rendering, dispcnt, |hw| {
                    write_tile4(hw, 2, index1);
                    write_tile4(hw, 33, index1);
                    write_tile4(hw, 34, index1);
                    set_sprite(hw, 0, [25, 50 | SIZE_1, 1]);
                });
                run_to(&mut hw, FRAME);
                write_at(&mut hw, moved_at, OAM + 2, 120 | SIZE_1);
                run_to(&mut hw, 2 * FRAME);
                for line in 25..41usize {
                    let x = if line >= first_moved_line { 120 } else { 50 };
                    let row = line - 25;
                    let expected: Vec<u16> = (0..WIDTH)
                        .map(|sx| if (x..x + 16).contains(&sx) { color(index1((sx - x) % 8, row % 8) as usize) } else { BACKDROP_COLOR })
                        .collect();
                    assert_eq!(hw.state.ppu.frame.line(line), expected, "{rendering:?}, DISPCNT {dispcnt:#x}, moved at {moved_at}: line {line}");
                }
            }
        }
    }

    /// With bit 5, line N + 1's sprites replace the buffer at line N's HBlank start, which is
    /// also when line N's last pixel (239) has its time: it must be drawn first. An 8 × 8
    /// sprite at x 232, y 23 ends on line 30: line 30's pixel 239 shows it, line 31's doesn't.
    /// (Per pixel: catch-up has drawn the line before HBlank start's own work anyway.)
    #[test]
    fn the_last_pixel_is_drawn_before_the_next_lines_sprites() {
        let hw = sprite_frame(Rendering::PerPixel, HBLANK_FREE, |hw| set_sprite(hw, 0, [23, 232, 1]));
        assert_eq!(hw.state.ppu.frame.pixel(239, 30), color(index1(7, 7) as usize), "line 30, the sprite's last row");
        assert_eq!(hw.state.ppu.frame.pixel(239, 31), BACKDROP_COLOR);
    }

    /// Off the left edge, the rest shows; past line 256, a sprite starts above the screen.
    #[test]
    fn clipped_and_wrapped() {
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, 0, |hw| {
                set_sprite(hw, 0, [100, 0x1FC, 1]); // X -4
                set_sprite(hw, 1, [252, 30, 1]); // Y 252: rows 4-7 on lines 0-3
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                tile1_at((0, 100), 0, (false, false), x + 4, y)
                    .or_else(|| tile1_at((30, 0), 0, (false, false), x, y + 4))
                    .unwrap_or(BACKDROP_COLOR)
            });
        }
    }

    /// A disabled sprite isn't drawn; in a bitmap mode, a sprite using tile numbers below 512
    /// isn't either, while one from 512 is.
    #[test]
    fn disabled_sprites_and_the_bitmap_modes_tile_limit() {
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, 0, |hw| set_sprite(hw, 0, [20 | DISABLED, 50, 1]));
            assert_screen(&hw, &format!("{rendering:?}: disabled"), |_, _| BACKDROP_COLOR);
            let hw = sprite_frame(rendering, 0, |hw| {
                write_tile4(hw, 512, index1);
                set_sprite(hw, 0, [20, 50, 1]);
                set_sprite(hw, 1, [20, 100, 512]);
                hw.poke(DISPCNT, MODE_3 | SHOW_OBJ);
            });
            assert_screen(&hw, &format!("{rendering:?}: mode 3"), |x, y| tile1_at((100, 20), 0, (false, false), x, y).unwrap_or(BACKDROP_COLOR));
        }
    }

    // Affine sprites.

    /// Attribute 0 bit 8 (affine) and 9 (double size); attribute 1 bits 9–13, the group.
    const AFFINE: u16 = 1 << 8;
    const DOUBLE_SIZE: u16 = 1 << 9;
    const GROUP_SHIFT: u16 = 9;
    /// 1.0 in the 8.8 parameters.
    const PARAM_ONE: u16 = 0x100;

    /// Set parameter group `group`'s PA, PB, PC, PD: entries 4g to 4g + 3, their fourth
    /// halfwords (OAM + 6, 8 bytes apart).
    fn set_group(hw: &mut Hardware, group: u32, matrix: [u16; 4]) {
        for (n, value) in matrix.into_iter().enumerate() {
            hw.poke(OAM + (group * 4 + n as u32) * 8 + 6, value);
        }
    }

    /// An affine sprite with the identity draws like a regular one.
    #[test]
    fn an_affine_sprite_with_the_identity() {
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, 0, |hw| {
                set_group(hw, 0, [PARAM_ONE, 0, 0, PARAM_ONE]);
                set_sprite(hw, 0, [20 | AFFINE, 50, 1]);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| tile1_at((50, 20), 0, (false, false), x, y).unwrap_or(BACKDROP_COLOR));
        }
    }

    /// Double size: a 16 × 16 box at (50, 20), the sprite in its middle at (54, 24).
    #[test]
    fn double_size_centres_the_sprite() {
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, 0, |hw| {
                set_group(hw, 0, [PARAM_ONE, 0, 0, PARAM_ONE]);
                set_sprite(hw, 0, [20 | AFFINE | DOUBLE_SIZE, 50, 1]);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| tile1_at((54, 24), 0, (false, false), x, y).unwrap_or(BACKDROP_COLOR));
        }
    }

    /// A quarter turn through group 3 (group 0 left all zeros, so reading the wrong group
    /// shows): PA 0, PB 1, PC -1, PD 0, so box pixel (ix, iy) shows sprite pixel (iy, 8 - ix),
    /// and column 0 (sprite row 8) is transparent.
    #[test]
    fn a_quarter_turn_through_its_own_group() {
        for rendering in RENDERINGS {
            let hw = sprite_frame(rendering, 0, |hw| {
                set_group(hw, 3, [0, PARAM_ONE, PARAM_ONE.wrapping_neg(), 0]);
                set_sprite(hw, 0, [20 | AFFINE, 50 | 3 << GROUP_SHIFT, 1]);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                let (Some(ix), Some(iy)) = (x.checked_sub(50).filter(|&c| c < 8), y.checked_sub(20).filter(|&r| r < 8)) else {
                    return BACKDROP_COLOR;
                };
                if ix == 0 { BACKDROP_COLOR } else { color(index1(iy, 8 - ix) as usize) }
            });
        }
    }
}
