//! The affine tiled backgrounds' decoding and address arithmetic, on plain values. Expected
//! values worked out by hand from GBATEK's layouts (the arithmetic in the comments), not from
//! the constants in `affine_tiles.rs`.

use super::*;

/// `BGnCNT` at `size` (bits 14–15), wrapping or not (bit 13), bases 0.
fn bgcnt(size: u16, wrap: bool) -> u16 {
    size << 14 | if wrap { 1 << 13 } else { 0 }
}

#[test]
fn bgcnt_decodes_bases_size_and_wrap() {
    // Character base 3 (bits 2-3: 0x000C), screen base 5 (bits 8-12: 0x0500), wrap (0x2000),
    // size 2 (0x8000).
    let bg = AffineBackground::new(0xA50C);
    assert_eq!(bg, AffineBackground { character_base: 3 * 0x4000, screen_base: 5 * 0x800, size: 512, wrap: true });
    assert!(!AffineBackground::new(0).wrap);
}

#[test]
fn the_four_sizes() {
    let size = |n| AffineBackground::new(bgcnt(n, false)).size;
    assert_eq!([size(0), size(1), size(2), size(3)], [128, 256, 512, 1024]);
}

/// A byte an entry, row by row: 16 tiles a row at 128 pixels, 128 at 1024.
#[test]
fn map_entries_go_row_by_row() {
    let small = AffineBackground::new(bgcnt(0, false));
    let at = |bg: &AffineBackground, x, y| bg.map_position((x, y));
    assert_eq!(at(&small, 0, 0), Some(MapPosition { entry: 0, in_tile: (0, 0) }));
    assert_eq!(at(&small, 13, 2), Some(MapPosition { entry: 1, in_tile: (5, 2) }), "tile (1, 0)");
    assert_eq!(at(&small, 0, 8), Some(MapPosition { entry: 16, in_tile: (0, 0) }), "tile (0, 1): 16 across");
    assert_eq!(at(&small, 127, 127), Some(MapPosition { entry: 255, in_tile: (7, 7) }), "the last of 16 × 16");
    let large = AffineBackground::new(bgcnt(3, false));
    assert_eq!(at(&large, 0, 8), Some(MapPosition { entry: 128, in_tile: (0, 0) }), "128 across");
    assert_eq!(at(&large, 1023, 1023), Some(MapPosition { entry: 128 * 128 - 1, in_tile: (7, 7) }));
}

#[test]
fn the_screen_base_moves_the_map() {
    let bg = AffineBackground::new(0x0300); // screen base 3: 6 KB in
    assert_eq!(bg.map_position((8, 0)).unwrap().entry, 3 * 0x800 + 1);
}

/// Not wrapping: anything outside 0..size is transparent, on every side.
#[test]
fn outside_is_transparent_without_wrap() {
    let bg = AffineBackground::new(bgcnt(0, false));
    for outside in [(128, 0), (0, 128), (-1, 0), (0, -1), (-200, 500)] {
        assert_eq!(bg.map_position(outside), None, "{outside:?}");
    }
}

/// Wrapping: modulo the size, so 128 is 0 and -1 is 127 at size 0.
#[test]
fn outside_wraps_with_wrap() {
    let bg = AffineBackground::new(bgcnt(0, true));
    assert_eq!(bg.map_position((128, 0)), bg.map_position((0, 0)));
    assert_eq!(bg.map_position((-1, 0)), Some(MapPosition { entry: 15, in_tile: (7, 0) }), "x 127: tile 15");
    assert_eq!(bg.map_position((-1, -1)), Some(MapPosition { entry: 255, in_tile: (7, 7) }));
    assert_eq!(bg.map_position((300, -300)), bg.map_position((300 - 256, -300 + 384)), "several sizes away");
    let large = AffineBackground::new(bgcnt(3, true));
    assert_eq!(large.map_position((1024 + 8, 0)), Some(MapPosition { entry: 1, in_tile: (0, 0) }), "1024 wraps at size 3");
}

/// 64 bytes a tile, 8 a row: tile 3, (5, 2) is 3·64 + 2·8 + 5.
#[test]
fn tile_pixels() {
    assert_eq!(AffineBackground::new(0).tile_pixel(3, (5, 2)), 213);
    assert_eq!(AffineBackground::new(0x0004).tile_pixel(0, (0, 0)), 0x4000, "character base 1");
    assert_eq!(AffineBackground::new(0).tile_pixel(255, (7, 7)), 255 * 64 + 63);
}

#[test]
fn palette_entries_are_the_index_but_0() {
    assert_eq!([palette_entry(0), palette_entry(1), palette_entry(255)], [None, Some(1), Some(255)]);
}

/// BG2 and BG3 as affine tiled backgrounds through `Hardware`, both renderings. Tiles 1–16 at
/// character base 0, each pixel its own palette entry; BG2's map at screen base 8 (16 KB in),
/// BG3's at 16 (32 KB in), each map position its own tile. Expected pictures worked out from
/// GBATEK's layouts in the helpers here.
mod drawing {
    use crate::hardware::Hardware;
    use crate::hardware::clocked::Timing;
    use crate::hardware::ppu::Rendering;
    use crate::hardware::ppu::frame::{HEIGHT, WIDTH};
    use crate::hardware::ppu::test_support::{
        BACKDROP, BG0CNT, BG2CNT, BG2HOFS, BG2PA, BG2PD, BG2VOFS, BG2X, BG2Y, BG3CNT, BG3PA, BG3PD, BG3X, DISPCNT, FRAME, MODE_1, MODE_2, ONE, RENDERINGS,
        SHOW_BG0, SHOW_BG2, SHOW_BG3, VRAM, run_to,
    };

    const BACKDROP_COLOR: u16 = 0x7C00;
    /// `BGnCNT`: wraparound (bit 13); the size's shift (bits 14–15); screen bases 8 and 16.
    const WRAP: u16 = 1 << 13;
    const SIZE_SHIFT: u16 = 14;
    const BG2_MAP: u32 = VRAM + 8 * 0x800;
    const BG3_MAP: u32 = VRAM + 16 * 0x800;
    const BG2_SCREEN_BASE: u16 = 8 << 8;
    const BG3_SCREEN_BASE: u16 = 16 << 8;
    /// `BGnCNT` priorities.
    const PRIORITY_0: u16 = 0;
    const PRIORITY_1: u16 = 1;

    /// Background palette entry `entry`'s colour: distinct, never the backdrop's.
    fn color(entry: usize) -> u16 {
        (entry * 37 % 0x7BFF + 1) as u16
    }

    /// Tile `tile`'s (1–16) colour index at `x`, `y`: 1–255, never 0.
    fn index(tile: usize, x: usize, y: usize) -> u8 {
        ((tile * 7 + x + 8 * y) % 255 + 1) as u8
    }

    /// The tile at map position `tx`, `ty`: 1–16.
    fn map_tile(tx: usize, ty: usize) -> u8 {
        (1 + (tx + 3 * ty) % 16) as u8
    }

    /// The colour at background position `bx`, `by` (inside the map): its tile from the map,
    /// that tile's pixel, the palette.
    fn background_color(bx: usize, by: usize) -> u16 {
        color(index(map_tile(bx / 8, by / 8) as usize, bx % 8, by % 8) as usize)
    }

    /// Write tiles 1–16: 64 bytes each, 8 a row. Halfword pokes (VRAM can't take a lone byte).
    fn write_tiles(hw: &mut Hardware) {
        for tile in 1..=16 {
            for y in 0..8 {
                for x in (0..8).step_by(2) {
                    let pair = u16::from_le_bytes([index(tile, x, y), index(tile, x + 1, y)]);
                    hw.poke(VRAM + (tile * 64 + y * 8 + x) as u32, pair);
                }
            }
        }
    }

    /// Write a `side`-pixel map at `map`: a byte an entry, `side / 8` a row.
    fn write_map(hw: &mut Hardware, map: u32, side: usize) {
        let tiles = side / 8;
        for ty in 0..tiles {
            for tx in (0..tiles).step_by(2) {
                hw.poke(map + (ty * tiles + tx) as u32, u16::from_le_bytes([map_tile(tx, ty), map_tile(tx + 1, ty)]));
            }
        }
    }

    /// `dispcnt`, BG2 set up by `bg2cnt` (plus its screen base) with a map of its size, both
    /// affine backgrounds' matrices the identity, the palette and tiles written, then
    /// `setup`; run one frame.
    fn affine_frame(rendering: Rendering, dispcnt: u16, bg2cnt: u16, setup: impl Fn(&mut Hardware)) -> Hardware {
        let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
        for entry in 1..256 {
            hw.poke(BACKDROP + 2 * entry as u32, color(entry));
        }
        hw.poke(BACKDROP, BACKDROP_COLOR);
        write_tiles(&mut hw);
        write_map(&mut hw, BG2_MAP, 128 << (bg2cnt >> SIZE_SHIFT));
        hw.poke(BG2CNT, bg2cnt | BG2_SCREEN_BASE);
        for register in [BG2PA, BG2PD, BG3PA, BG3PD] {
            hw.poke(register, ONE);
        }
        hw.poke(DISPCNT, dispcnt);
        setup(&mut hw);
        run_to(&mut hw, FRAME);
        hw
    }

    /// The screen expected when screen pixel (x, y) shows background position `map(x, y)`, or
    /// the backdrop where that's `None`.
    fn assert_screen(hw: &Hardware, what: &str, map: impl Fn(i32, i32) -> Option<(usize, usize)>) {
        for y in 0..HEIGHT {
            let expected: Vec<u16> = (0..WIDTH).map(|x| map(x as i32, y as i32).map_or(BACKDROP_COLOR, |(bx, by)| background_color(bx, by))).collect();
            assert_eq!(hw.state.ppu.frame.line(y), expected, "{what}: line {y}");
        }
    }

    /// Inside `0..side` on both axes, as a background position; `None` outside.
    fn inside(side: i32, bx: i32, by: i32) -> Option<(usize, usize)> {
        ((0..side).contains(&bx) && (0..side).contains(&by)).then_some((bx as usize, by as usize))
    }

    /// The identity: the 128 × 128 map at the top left as laid out, transparent past it.
    #[test]
    fn the_identity_shows_the_map_as_laid_out() {
        for rendering in RENDERINGS {
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG2, 0, |_| {});
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| inside(128, x, y));
        }
    }

    /// Wraparound on: the 128 × 128 map repeats across the screen.
    #[test]
    fn wraparound_repeats_the_map() {
        for rendering in RENDERINGS {
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG2, WRAP, |_| {});
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| Some((x as usize % 128, y as usize % 128)));
        }
    }

    /// Size 1 (256 × 256) covers the screen; size 3 (1024), reached at (900, 800), ends 124
    /// pixels across (900 + 124 = 1024).
    #[test]
    fn the_larger_sizes() {
        for rendering in RENDERINGS {
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG2, 1 << SIZE_SHIFT, |_| {});
            assert_screen(&hw, &format!("{rendering:?}: size 1"), |x, y| inside(256, x, y));
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG2, 3 << SIZE_SHIFT, |hw| {
                hw.poke(BG2X, 900u32 << 8);
                hw.poke(BG2Y, 800u32 << 8);
            });
            assert_screen(&hw, &format!("{rendering:?}: size 3"), |x, y| inside(1024, x + 900, y + 800));
        }
    }

    /// A negative reference point with wraparound: -10 is 118 at size 0.
    #[test]
    fn negative_positions_wrap() {
        for rendering in RENDERINGS {
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG2, WRAP, |hw| hw.poke(BG2X, (-10i32 << 8) as u32));
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| Some(((x - 10).rem_euclid(128) as usize, y as usize % 128)));
        }
    }

    /// `BG2HOFS` / `BG2VOFS` "are ignored in Rotation/Scaling ... modes".
    #[test]
    fn the_scroll_registers_are_ignored() {
        for rendering in RENDERINGS {
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG2, 0, |hw| {
                hw.poke(BG2HOFS, 50u16);
                hw.poke(BG2VOFS, 30u16);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| inside(128, x, y));
        }
    }

    /// `PA` = `PD` = 2.0: each screen pixel steps two background pixels, so the map shrinks to
    /// 64 × 64 on screen.
    #[test]
    fn double_steps_shrink_the_map() {
        for rendering in RENDERINGS {
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG2, 0, |hw| {
                hw.poke(BG2PA, 2 * ONE);
                hw.poke(BG2PD, 2 * ONE);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| inside(128, 2 * x, 2 * y));
        }
    }

    /// BG3 draws by its own `BGnCNT` and affine registers: `BG3X` = 20 while `BG2X` = 50, and
    /// BG3 doesn't wrap while BG2 does (so BG2's settings on BG3 would show). Alone in mode
    /// 2, then with BG2, each in front in turn.
    #[test]
    fn bg3_by_its_own_registers() {
        for rendering in RENDERINGS {
            let setup = |priorities: (u16, u16)| {
                move |hw: &mut Hardware| {
                    write_map(hw, BG3_MAP, 128);
                    hw.poke(BG3CNT, priorities.1 | BG3_SCREEN_BASE);
                    hw.poke(BG2CNT, priorities.0 | WRAP | BG2_SCREEN_BASE);
                    hw.poke(BG3X, 20u32 << 8);
                    hw.poke(BG2X, 50u32 << 8);
                }
            };
            let bg3 = |x: i32, y: i32| inside(128, x + 20, y);
            let bg2 = |x: i32, y: i32| Some(((x as usize + 50) % 128, y as usize % 128));
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG3, 0, setup((PRIORITY_0, PRIORITY_0)));
            assert_screen(&hw, &format!("{rendering:?}: BG3 alone"), bg3);
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG2 | SHOW_BG3, 0, setup((PRIORITY_1, PRIORITY_0)));
            assert_screen(&hw, &format!("{rendering:?}: BG3 in front"), |x, y| bg3(x, y).or(bg2(x, y)));
            let hw = affine_frame(rendering, MODE_2 | SHOW_BG2 | SHOW_BG3, 0, setup((PRIORITY_0, PRIORITY_1)));
            assert_screen(&hw, &format!("{rendering:?}: BG2 in front"), bg2);
        }
    }

    /// Mode 1: affine BG2 over text BG0 by priority, BG0 showing where BG2 is transparent
    /// (past its 128 × 128 map). BG0: tile 0 at character base 3, all colour index 1, map at
    /// screen base 26 all zeros (tile 0, palette 0): palette entry 1 everywhere.
    #[test]
    fn mode_1_mixes_text_and_affine() {
        const BG0_TILES: u32 = VRAM + 3 * 0x4000;
        const BG0_SETUP: u16 = 3 << 2 | 26 << 8;
        for rendering in RENDERINGS {
            for (bg0_priority, bg2_priority) in [(PRIORITY_1, PRIORITY_0), (PRIORITY_0, PRIORITY_1)] {
                let hw = affine_frame(rendering, MODE_1 | SHOW_BG0 | SHOW_BG2, bg2_priority, |hw| {
                    for offset in (0..32).step_by(2) {
                        hw.poke(BG0_TILES + offset, 0x1111u16); // eight 4-bit pixels of index 1
                    }
                    hw.poke(BG0CNT, bg0_priority | BG0_SETUP);
                });
                let bg2_front = bg2_priority < bg0_priority;
                for y in 0..HEIGHT {
                    let expected: Vec<u16> = (0..WIDTH)
                        .map(|x| match inside(128, x as i32, y as i32) {
                            Some((bx, by)) if bg2_front => background_color(bx, by),
                            _ => color(1),
                        })
                        .collect();
                    assert_eq!(hw.state.ppu.frame.line(y), expected, "{rendering:?}, BG2 in front: {bg2_front}, line {y}");
                }
            }
        }
    }
}
