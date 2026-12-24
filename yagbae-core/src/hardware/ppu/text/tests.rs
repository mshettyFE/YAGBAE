//! The text backgrounds' decoding and address arithmetic, on plain values. 
use super::*;

/// `BGnCNT` with screen base 0 and everything else 0, at `size` (0–3, bits 14–15).
fn sized(size: u16) -> u16 {
    size << 14
}

#[test]
fn bgcnt_decodes_bases_colours_and_size() {
    // Character base 2 (bits 2-3: 0x0008), 256 colours (bit 7: 0x0080), screen base 31
    // (bits 8-12: 0x1F00), size 3 (bits 14-15: 0xC000).
    let bg = TextBackground::new(0xDF88, 0, 0);
    assert_eq!(bg.character_base, 2 * 0x4000);
    assert_eq!(bg.screen_base, 31 * 0x800);
    assert_eq!(bg.colors, TileColors::TwoFiftySix);
    assert_eq!((bg.blocks, bg.size()), ((2, 2), (512, 512)));
    assert_eq!(TextBackground::new(0, 0, 0).colors, TileColors::Sixteen);
}

#[test]
fn the_four_sizes() {
    let size = |n| TextBackground::new(sized(n), 0, 0).size();
    assert_eq!([size(0), size(1), size(2), size(3)], [(256, 256), (512, 256), (256, 512), (512, 512)]);
}

#[test]
fn the_scroll_registers_are_kept() {
    assert_eq!(TextBackground::new(0, 300, 17).scroll, (300, 17));
}

/// Within one block: 2 bytes an entry, 32 entries (64 bytes) a row of tiles.
#[test]
fn map_entries_go_row_by_row_within_a_block() {
    let bg = TextBackground::new(sized(0), 0, 0);
    let at = |x, y| bg.map_position(x, y);
    assert_eq!(at(0, 0), MapPosition { entry: 0, in_tile: (0, 0) });
    assert_eq!(at(13, 2), MapPosition { entry: 2, in_tile: (5, 2) }, "tile (1, 0)");
    assert_eq!(at(0, 8), MapPosition { entry: 64, in_tile: (0, 0) }, "tile (0, 1)");
    assert_eq!(at(255, 159), MapPosition { entry: (19 * 32 + 31) * 2, in_tile: (7, 7) }, "tile (31, 19)");
}

#[test]
fn the_screen_base_moves_the_map() {
    let bg = TextBackground::new(0x0100, 0, 0); // screen base 1: 2 KB in
    assert_eq!(bg.map_position(8, 0).entry, 0x800 + 2);
}

/// The scroll is added before the lookup, and wraps at the background's size: at 256 × 256,
/// x = 251 scrolled by 5 is background x 256, which is 0.
#[test]
fn scrolling_offsets_and_wraps() {
    let bg = TextBackground::new(sized(0), 5, 0);
    assert_eq!(bg.map_position(0, 0), MapPosition { entry: 0, in_tile: (5, 0) });
    assert_eq!(bg.map_position(251, 0), MapPosition { entry: 0, in_tile: (0, 0) }, "wrapped");
    let far = TextBackground::new(sized(0), 511, 511);
    assert_eq!(far.map_position(0, 0), MapPosition { entry: (31 * 32 + 31) * 2, in_tile: (7, 7) }, "511 is 255 at size 0");
}

/// The blocks: SC1 at +2 KB, SC2 at +4 KB, SC3 at +6 KB. Two across (size 1): SC0 SC1. Two
/// down (size 2): SC0 above SC1. Two by two (size 3): SC0 SC1 above SC2 SC3. Reached by
/// scrolling 256 across and/or down, from screen pixel (0, 0).
#[test]
fn larger_backgrounds_are_blocks_of_32_by_32_tiles() {
    let block_at = |size, h, v| TextBackground::new(sized(size), h, v).map_position(0, 0).entry;
    // Size 1, 512 × 256: right is SC1; down 256 wraps (only 256 high).
    assert_eq!([block_at(1, 256, 0), block_at(1, 0, 256)], [0x800, 0]);
    // Size 2, 256 × 512: down is SC1; right 256 wraps.
    assert_eq!([block_at(2, 0, 256), block_at(2, 256, 0)], [0x800, 0]);
    // Size 3, 512 × 512.
    assert_eq!([block_at(3, 256, 0), block_at(3, 0, 256), block_at(3, 256, 256)], [0x800, 0x1000, 0x1800]);
    // And a tile inside SC3: tile (1, 2) of the block, 2 + 64·2 bytes in.
    assert_eq!(TextBackground::new(sized(3), 256 + 8, 256 + 16).map_position(0, 0).entry, 0x1800 + 2 * 64 + 2);
    // 512 wraps to 0 at size 3.
    assert_eq!(TextBackground::new(sized(3), 511, 0).map_position(1, 0).entry, 0);
}

/// Bits 0-9 tile, 10 horizontal flip, 11 vertical flip, 12-15 palette.
#[test]
fn map_entries_decode() {
    // 0x3405 = 0011 0100 0000 0101: palette 3, vertical flip 0, horizontal flip 1, tile 5.
    assert_eq!(MapEntry::new(0x3405), MapEntry { tile: 5, horizontal_flip: true, vertical_flip: false, palette: 3 });
    assert_eq!(MapEntry::new(0xFFFF), MapEntry { tile: 1023, horizontal_flip: true, vertical_flip: true, palette: 15 });
    assert_eq!(MapEntry::new(0x0800), MapEntry { tile: 0, horizontal_flip: false, vertical_flip: true, palette: 0 });
}

#[test]
fn flips_mirror_the_position_in_the_tile() {
    let entry = |h, v| MapEntry { tile: 0, horizontal_flip: h, vertical_flip: v, palette: 0 };
    assert_eq!(
        [entry(false, false).flipped((1, 2)), entry(true, false).flipped((1, 2)), entry(false, true).flipped((1, 2)), entry(true, true).flipped((1, 2))],
        [(1, 2), (6, 2), (1, 5), (6, 5)]
    );
}

/// 16 colours: 32 bytes a tile, 4 a row, 2 pixels a byte, the left one low.
#[test]
fn sixteen_colour_tile_pixels() {
    let bg = TextBackground::new(0, 0, 0);
    // Tile 3, (5, 2): 3·32 + 2·4 + 5/2 = 96 + 8 + 2.
    assert_eq!(bg.tile_pixel(3, (5, 2)), TilePixel { byte: 106, half: Some(Half::High) });
    assert_eq!(bg.tile_pixel(3, (4, 2)), TilePixel { byte: 106, half: Some(Half::Low) });
    let based = TextBackground::new(0x0004, 0, 0); // character base 1: 16 KB in
    assert_eq!(based.tile_pixel(0, (0, 0)).byte, 0x4000);
}

/// 256 colours: 64 bytes a tile, 8 a row, a byte a pixel.
#[test]
fn two_fifty_six_colour_tile_pixels() {
    let bg = TextBackground::new(0x0080, 0, 0);
    // Tile 3, (5, 2): 3·64 + 2·8 + 5 = 192 + 16 + 5.
    assert_eq!(bg.tile_pixel(3, (5, 2)), TilePixel { byte: 213, half: None });
}

#[test]
fn the_colour_index_is_the_pixels_half_or_the_byte() {
    let pixel = |half| TilePixel { byte: 0, half };
    assert_eq!([pixel(Some(Half::Low)).index(0xA7), pixel(Some(Half::High)).index(0xA7), pixel(None).index(0xA7)], [0x7, 0xA, 0xA7]);
}

/// Index 0 is transparent in every palette; otherwise bank · 16 + index, or the index alone.
#[test]
fn palette_entries() {
    let entry = MapEntry { tile: 0, horizontal_flip: false, vertical_flip: false, palette: 2 };
    assert_eq!(entry.palette_entry(TileColors::Sixteen, 5), Some(37));
    assert_eq!(entry.palette_entry(TileColors::Sixteen, 0), None);
    assert_eq!(MapEntry { palette: 15, ..entry }.palette_entry(TileColors::Sixteen, 15), Some(255));
    assert_eq!(entry.palette_entry(TileColors::TwoFiftySix, 200), Some(200), "the palette number is ignored");
    assert_eq!(entry.palette_entry(TileColors::TwoFiftySix, 0), None);
}

/// BG0 in mode 0 through `Hardware`, both renderings: tiles where the map puts them, the
/// flips, the palette banks, 256 colours, scrolling and wrapping, the larger maps. The map is
/// at screen base 16 (32 KB in) and the tiles at character base 0, apart.
mod drawing {
    use super::super::super::Rendering;
    use super::super::super::frame::{HEIGHT, WIDTH};
    use super::super::super::test_support::{BACKDROP, BG0CNT, BG0HOFS, BG0VOFS, DISPCNT, FRAME, MODE_0, RENDERINGS, SHOW_BG0, VRAM, run_to};
    use crate::hardware::Hardware;
    use crate::hardware::clocked::Timing;

    const BACKDROP_COLOR: u16 = 0x7C00;
    /// `BG0CNT`'s screen base 16: the map at VRAM + 32 KB.
    const SCREEN_BASE_16: u16 = 16 << 8;
    const MAP: u32 = VRAM + 16 * 0x800;
    /// `BG0CNT`: 256 colours, and character base 1 (tiles at VRAM + 16 KB).
    const COLORS_256: u16 = 1 << 7;
    const CHARACTER_BASE_1: u16 = 1 << 2;
    /// Map entry bits: the flips, and the palette number's shift.
    const H_FLIP: u16 = 1 << 10;
    const V_FLIP: u16 = 1 << 11;
    const PALETTE_SHIFT: u16 = 12;

    /// Background palette entry `entry`'s colour: distinct, never the backdrop's.
    fn color(entry: usize) -> u16 {
        (entry * 37 % 0x7BFF + 1) as u16
    }

    /// Tile 1's 4-bit colour indices: 1–15, never 0, different across the tile.
    fn index1(x: usize, y: usize) -> u8 {
        ((x + 2 * y) % 15 + 1) as u8
    }

    /// Write 4-bit tile `tile` at character base 0: 32 bytes, 4 a row, the left pixel of each
    /// byte in its low half. Halfword pokes (VRAM can't take a lone byte).
    fn write_tile4(hw: &mut Hardware, tile: u32, index: impl Fn(usize, usize) -> u8) {
        for y in 0..8 {
            for x in (0..8).step_by(4) {
                let byte = |x: usize| index(x, y) | index(x + 1, y) << 4;
                hw.poke(VRAM + tile * 32 + (y * 4 + x / 2) as u32, u16::from_le_bytes([byte(x), byte(x + 2)]));
            }
        }
    }

    /// Write map entry `entry` at tile `tx`, `ty` of block `block`: 2 KB a block, 64 bytes a
    /// row of 32 entries.
    fn write_entry(hw: &mut Hardware, block: u32, tx: usize, ty: usize, entry: u16) {
        hw.poke(MAP + block * 0x800 + ((ty * 32 + tx) * 2) as u32, entry);
    }

    /// Mode 0 hardware with BG0 shown, `bgcnt` (plus screen base 16), the palette and backdrop
    /// set and tile 1 written, then `setup`; run one frame.
    fn bg0_frame(rendering: Rendering, bgcnt: u16, setup: impl Fn(&mut Hardware)) -> Hardware {
        let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
        for entry in 1..256 {
            hw.poke(BACKDROP + 2 * entry as u32, color(entry));
        }
        hw.poke(BACKDROP, BACKDROP_COLOR);
        write_tile4(&mut hw, 1, index1);
        hw.poke(BG0CNT, bgcnt | SCREEN_BASE_16);
        hw.poke(DISPCNT, MODE_0 | SHOW_BG0);
        setup(&mut hw);
        run_to(&mut hw, FRAME);
        hw
    }

    /// The expected screen: `pixel(x, y)` gives the palette entry there, or `None` for the
    /// backdrop.
    fn assert_screen(hw: &Hardware, what: &str, pixel: impl Fn(usize, usize) -> Option<usize>) {
        for y in 0..HEIGHT {
            let expected: Vec<u16> = (0..WIDTH).map(|x| pixel(x, y).map_or(BACKDROP_COLOR, color)).collect();
            assert_eq!(hw.state.ppu.frame.line(y), expected, "{what}: line {y}");
        }
    }

    /// One map entry pointing at tile 1, at tile (2, 1): pixels 16–23 across, 8–15 down. Every
    /// other entry is 0, tile 0, all transparent: the backdrop.
    #[test]
    fn a_tile_lands_where_its_map_entry_puts_it() {
        for rendering in RENDERINGS {
            let hw = bg0_frame(rendering, 0, |hw| write_entry(hw, 0, 2, 1, 1));
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                ((16..24).contains(&x) && (8..16).contains(&y)).then(|| index1(x - 16, y - 8) as usize)
            });
        }
    }

    /// Tile 1 four times along the top: as is, mirrored across, mirrored down, both.
    #[test]
    fn flips_mirror_the_tile() {
        for rendering in RENDERINGS {
            let hw = bg0_frame(rendering, 0, |hw| {
                for (tx, flips) in [0, H_FLIP, V_FLIP, H_FLIP | V_FLIP].into_iter().enumerate() {
                    write_entry(hw, 0, tx, 0, 1 | flips);
                }
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                let (px, py) = (x % 8, y);
                (y < 8 && x < 32).then(|| match x / 8 {
                    0 => index1(px, py),
                    1 => index1(7 - px, py),
                    2 => index1(px, 7 - py),
                    _ => index1(7 - px, 7 - py),
                } as usize)
            });
        }
    }

    /// 16-colour tiles: the entry's palette number picks the bank, entry `bank · 16 + index`.
    #[test]
    fn the_palette_number_picks_the_bank() {
        for rendering in RENDERINGS {
            let hw = bg0_frame(rendering, 0, |hw| write_entry(hw, 0, 0, 0, 1 | 3 << PALETTE_SHIFT));
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| (x < 8 && y < 8).then(|| 3 * 16 + index1(x, y) as usize));
        }
    }

    /// 256 colours: 64 bytes a tile, a byte a pixel, the index the palette entry itself (the
    /// palette number ignored). Tiles at character base 1.
    #[test]
    fn two_fifty_six_colours() {
        let index8 = |x: usize, y: usize| (y * 8 + x) * 3 + 1; // 1–190
        for rendering in RENDERINGS {
            let hw = bg0_frame(rendering, COLORS_256 | CHARACTER_BASE_1, |hw| {
                for y in 0..8 {
                    for x in (0..8).step_by(2) {
                        let pair = u16::from_le_bytes([index8(x, y) as u8, index8(x + 1, y) as u8]);
                        hw.poke(VRAM + 0x4000 + 64 + (y * 8 + x) as u32, pair); // tile 1
                    }
                }
                write_entry(hw, 0, 1, 0, 1 | 7 << PALETTE_SHIFT);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| ((8..16).contains(&x) && y < 8).then(|| index8(x - 8, y)));
        }
    }

    /// Every entry tile 1, each tile in its own bank (`(tx + ty) % 16`), scrolled by 300, 250:
    /// screen (x, y) shows background ((x + 300) % 256, (y + 250) % 256), wrapping both ways.
    #[test]
    fn scrolling_moves_and_wraps() {
        for rendering in RENDERINGS {
            let hw = bg0_frame(rendering, 0, |hw| {
                for ty in 0..32 {
                    for tx in 0..32 {
                        write_entry(hw, 0, tx, ty, 1 | (((tx + ty) % 16) as u16) << PALETTE_SHIFT);
                    }
                }
                hw.poke(BG0HOFS, 300u16);
                hw.poke(BG0VOFS, 250u16);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                let (bx, by) = ((x + 300) % 256, (y + 250) % 256);
                Some(((bx / 8 + by / 8) % 16) * 16 + index1(bx % 8, by % 8) as usize)
            });
        }
    }

    /// The larger sizes: a block's whole area in one bank, so the screen shows which block is
    /// there. Size 1 scrolled 256 across shows SC1; size 3 scrolled 256 down shows SC2, and
    /// 256 both ways SC3.
    #[test]
    fn larger_maps_show_their_other_blocks() {
        for rendering in RENDERINGS {
            for (size, scroll, block) in [(1u16, (256u16, 0u16), 1u32), (3, (0, 256), 2), (3, (256, 256), 3)] {
                let hw = bg0_frame(rendering, size << 14, |hw| {
                    for b in 0..4 {
                        for ty in 0..32 {
                            for tx in 0..32 {
                                write_entry(hw, b, tx, ty, 1 | (b as u16 + 1) << PALETTE_SHIFT);
                            }
                        }
                    }
                    hw.poke(BG0HOFS, scroll.0);
                    hw.poke(BG0VOFS, scroll.1);
                });
                assert_screen(&hw, &format!("{rendering:?}, size {size}"), |x, y| Some((block as usize + 1) * 16 + index1(x % 8, y % 8) as usize));
            }
        }
    }

    /// BG0 not shown: the backdrop, whatever the map says.
    #[test]
    fn hidden_bg0_shows_the_backdrop() {
        for rendering in RENDERINGS {
            let hw = bg0_frame(rendering, 0, |hw| {
                write_entry(hw, 0, 0, 0, 1);
                hw.poke(DISPCNT, MODE_0);
            });
            assert_screen(&hw, &format!("{rendering:?}"), |_, _| None);
        }
    }

    /// All four backgrounds, and priority: which one is in front, ties, transparent pixels
    /// showing the layer behind, each background's own registers, and mode 1's two.
    mod layers {
        use super::*;
        use crate::hardware::ppu::test_support::{IO, LINE};

        const MODE_1: u16 = 1;

        /// Background `n`'s map: screen base 16 + 4n, 8 KB apart (room for size 3 each).
        fn screen_base(n: usize) -> u16 {
            ((16 + 4 * n) << 8) as u16
        }

        fn map_base(n: usize) -> u32 {
            VRAM + ((16 + 4 * n) * 0x800) as u32
        }

        /// `BGnCNT` at 0x008 + 2n; `BGnHOFS` at 0x010 + 4n, `BGnVOFS` 2 after it.
        fn bgcnt(n: usize) -> u32 {
            IO + 0x008 + 2 * n as u32
        }

        fn hofs(n: usize) -> u32 {
            IO + 0x010 + 4 * n as u32
        }

        /// Tile 2: a checkerboard, index 0 (transparent) where `x + y` is even, tile 1's index
        /// elsewhere.
        fn index2(x: usize, y: usize) -> u8 {
            if (x + y) % 2 == 0 { 0 } else { index1(x, y) }
        }

        /// The palette entry background `n` shows at screen `x`, `y` with tile 1 everywhere in
        /// its own bank, `n + 1`: the colour says which background it is.
        fn bg_entry(n: usize, x: usize, y: usize) -> usize {
            (n + 1) * 16 + index1(x % 8, y % 8) as usize
        }

        /// Fill background `n`'s map (block 0) with `tile`, in palette bank `n + 1`.
        fn fill_map(hw: &mut Hardware, n: usize, tile: u16) {
            for entry in 0..32 * 32 {
                hw.poke(map_base(n) + 2 * entry, tile | ((n + 1) as u16) << PALETTE_SHIFT);
            }
        }

        /// `mode` with backgrounds `shown`, each background's priority from `priorities`, its
        /// own map filled with tile 1, tiles 1 and 2 written, then `setup`; run one frame.
        fn layers_frame(rendering: Rendering, mode: u16, shown: &[usize], priorities: [u16; 4], setup: impl Fn(&mut Hardware)) -> Hardware {
            let mut hw = layers_hw(rendering, mode, shown, priorities, setup);
            run_to(&mut hw, FRAME);
            hw
        }

        /// `layers_frame`'s setup, not run yet.
        fn layers_hw(rendering: Rendering, mode: u16, shown: &[usize], priorities: [u16; 4], setup: impl Fn(&mut Hardware)) -> Hardware {
            let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
            for entry in 1..256 {
                hw.poke(BACKDROP + 2 * entry as u32, color(entry));
            }
            hw.poke(BACKDROP, BACKDROP_COLOR);
            write_tile4(&mut hw, 1, index1);
            write_tile4(&mut hw, 2, index2);
            for n in 0..4 {
                hw.poke(bgcnt(n), priorities[n] | screen_base(n));
                fill_map(&mut hw, n, 1);
            }
            hw.poke(DISPCNT, shown.iter().fold(mode, |dispcnt, n| dispcnt | 1 << (8 + n)));
            setup(&mut hw);
            hw
        }

        /// The better (lower) priority is in front, whichever background number it is.
        #[test]
        fn the_better_priority_is_in_front() {
            for rendering in RENDERINGS {
                let hw = layers_frame(rendering, MODE_0, &[0, 1], [2, 1, 0, 0], |_| {});
                assert_screen(&hw, &format!("{rendering:?}: BG1 at 1 over BG0 at 2"), |x, y| Some(bg_entry(1, x, y)));
                let hw = layers_frame(rendering, MODE_0, &[0, 1], [0, 1, 0, 0], |_| {});
                assert_screen(&hw, &format!("{rendering:?}: BG0 at 0 over BG1 at 1"), |x, y| Some(bg_entry(0, x, y)));
            }
        }

        /// Equal priorities: the lower background number is in front ("BG0 is having the
        /// highest, and BG3 the lowest priority").
        #[test]
        fn ties_go_to_the_lower_number() {
            for rendering in RENDERINGS {
                for (shown, front) in [(&[0, 1, 2, 3][..], 0), (&[1, 2, 3], 1), (&[2, 3], 2), (&[3], 3)] {
                    let hw = layers_frame(rendering, MODE_0, shown, [1; 4], |_| {});
                    assert_screen(&hw, &format!("{rendering:?}: {shown:?} all at 1"), |x, y| Some(bg_entry(front, x, y)));
                }
            }
        }

        /// Every assignment of the priorities 0–3 to the four backgrounds (24): the one with
        /// priority 0 is in front. Line 0 only: the order doesn't depend on the line, and 48
        /// whole frames would take seconds.
        #[test]
        fn every_order_of_the_four() {
            for rendering in RENDERINGS {
                for packed in 0..4 * 4 * 4 * 4 {
                    let priorities: [u16; 4] = std::array::from_fn(|n| (packed >> (2 * n) & 3) as u16);
                    let mut sorted = priorities;
                    sorted.sort();
                    if sorted != [0, 1, 2, 3] {
                        continue; // not a permutation
                    }
                    let front = priorities.iter().position(|&p| p == 0).unwrap();
                    let mut hw = layers_hw(rendering, MODE_0, &[0, 1, 2, 3], priorities, |_| {});
                    run_to(&mut hw, LINE);
                    let expected: Vec<u16> = (0..WIDTH).map(|x| color(bg_entry(front, x, 0))).collect();
                    assert_eq!(hw.state.ppu.frame.line(0), expected, "{rendering:?}: priorities {priorities:?}");
                }
            }
        }

        /// BG0 in front with a checkerboard tile: its transparent pixels (index 0) show BG1
        /// behind, its others show BG0. (Index 0's transparency on screen, which one layer
        /// alone can't show: the backdrop is palette entry 0.)
        #[test]
        fn a_transparent_pixel_shows_the_layer_behind() {
            for rendering in RENDERINGS {
                let hw = layers_frame(rendering, MODE_0, &[0, 1], [0, 1, 0, 0], |hw| fill_map(hw, 0, 2));
                assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                    Some(if index2(x % 8, y % 8) == 0 { bg_entry(1, x, y) } else { bg_entry(0, x, y) })
                });
            }
        }

        /// Each background scrolls by its own `BGnHOFS` / `BGnVOFS`: all four set differently,
        /// one shown at a time, its map patterned by tile position.
        #[test]
        fn each_background_scrolls_by_its_own_registers() {
            let scroll = |n: usize| (10 * n + 3, 7 * n + 1);
            for rendering in RENDERINGS {
                for n in 0..4 {
                    let hw = layers_frame(rendering, MODE_0, &[n], [0; 4], |hw| {
                        for ty in 0..32 {
                            for tx in 0..32 {
                                hw.poke(map_base(n) + 2 * (ty * 32 + tx) as u32, 1 | (((tx + ty) % 16) as u16) << PALETTE_SHIFT);
                            }
                        }
                        for k in 0..4 {
                            hw.poke(hofs(k), scroll(k).0 as u16);
                            hw.poke(hofs(k) + 2, scroll(k).1 as u16);
                        }
                    });
                    assert_screen(&hw, &format!("{rendering:?}: BG{n}"), |x, y| {
                        let (bx, by) = ((x + scroll(n).0) % 256, (y + scroll(n).1) % 256);
                        Some(((bx / 8 + by / 8) % 16) * 16 + index1(bx % 8, by % 8) as usize)
                    });
                }
            }
        }

        /// Mode 1's BG0 and BG1 are text backgrounds; it has no BG3. (Its BG2 is affine, not
        /// drawn yet.)
        #[test]
        fn mode_1_has_text_bg0_and_bg1() {
            for rendering in RENDERINGS {
                let hw = layers_frame(rendering, MODE_1, &[1, 3], [0; 4], |_| {});
                assert_screen(&hw, &format!("{rendering:?}: BG1 shown"), |x, y| Some(bg_entry(1, x, y)));
                let hw = layers_frame(rendering, MODE_1, &[3], [0; 4], |_| {});
                assert_screen(&hw, &format!("{rendering:?}: BG3 alone"), |_, _| None);
            }
        }
    }
}
