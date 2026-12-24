//! The `MOSAIC` register and the blocks, on plain values.

use super::*;

/// Each size is stored minus 1: background 6 × 3 (5, 2), sprites 16 × 1 (15, 0).
#[test]
fn the_register_decodes() {
    let mosaic = Mosaic::new(0x0F25);
    assert_eq!(mosaic.backgrounds, Block { width: 6, height: 3 });
    assert_eq!(mosaic.sprites, Block { width: 16, height: 1 });
    assert_eq!(Mosaic::new(0).backgrounds, Block { width: 1, height: 1 }, "all zero: no visible mosaic");
}

/// GBATEK's example, H-Size 5: pixels 0-5 show pixel 0, 6-11 pixel 6.
#[test]
fn blocks_are_aligned_to_the_screen() {
    let block = Block { width: 6, height: 3 };
    let xs: Vec<_> = [0, 5, 6, 11, 12].into_iter().map(|x| block.origin(x, 0).0).collect();
    assert_eq!(xs, [0, 0, 6, 6, 12]);
    assert_eq!([block.origin(0, 2), block.origin(0, 3), block.origin(7, 8)], [(0, 0), (0, 3), (6, 6)]);
    assert_eq!([block.lines_in(0), block.lines_in(2), block.lines_in(3), block.lines_in(8)], [0, 2, 0, 2]);
}

#[test]
fn a_1_by_1_block_is_each_pixel_itself() {
    let block = Block { width: 1, height: 1 };
    assert_eq!([block.origin(7, 9), block.origin(239, 159)], [(7, 9), (239, 159)]);
}

/// Mosaic through `Hardware`, both renderings: each layer kind showing, at every pixel, its
/// unmosaicked picture at the block's top-left pixel. Expected pictures worked out in the
/// tests.
mod drawing {
    use crate::hardware::Hardware;
    use crate::hardware::clocked::Timing;
    use crate::hardware::ppu::Rendering;
    use crate::hardware::ppu::frame::{HEIGHT, WIDTH};
    use crate::hardware::ppu::test_support::{
        BACKDROP, BG0CNT, BG0HOFS, BG0VOFS, BG2CNT, BG2PA, BG2PD, BG2X, DISPCNT, FRAME, MODE_0, MODE_3, MOSAIC, ONE, RENDERINGS, SHOW_BG0, SHOW_BG2, VRAM,
        run_to,
    };

    const BACKDROP_COLOR: u16 = 0x7C00;
    /// `BGnCNT` bit 6; a sprite's attribute 0 bit 12; `DISPCNT` bit 12 (OBJ shown).
    const BG_MOSAIC: u16 = 1 << 6;
    const OBJ_MOSAIC: u16 = 1 << 12;
    const SHOW_OBJ: u16 = 1 << 12;
    /// `MOSAIC`: backgrounds 4 × 3 (stored 3, 2), sprites 4 × 4 (3, 3).
    const BLOCKS: u16 = 0x3323;

    fn assert_screen(hw: &Hardware, what: &str, pixel: impl Fn(usize, usize) -> u16) {
        for y in 0..HEIGHT {
            let expected: Vec<u16> = (0..WIDTH).map(|x| pixel(x, y)).collect();
            assert_eq!(hw.state.ppu.frame.line(y), expected, "{what}: line {y}");
        }
    }

    /// A colour per mode 3 bitmap pixel.
    fn pattern(x: usize, y: usize) -> u16 {
        ((x * 7 + y * 131) % 0x7C00) as u16
    }

    /// Mode 3, BG2 shown with `bg2cnt`, the bitmap `pattern`, `MOSAIC` set, PA = 1, PD = `pd`,
    /// BG2X `x0`; one frame.
    fn mode3_frame(rendering: Rendering, bg2cnt: u16, pd: u16, x0: u32) -> Hardware {
        let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                hw.poke(VRAM + 2 * (y * WIDTH + x) as u32, pattern(x, y));
            }
        }
        hw.poke(BACKDROP, BACKDROP_COLOR);
        hw.poke(BG2CNT, bg2cnt);
        hw.poke(BG2PA, ONE);
        hw.poke(BG2PD, pd);
        hw.poke(BG2X, x0 << 8);
        hw.poke(MOSAIC, BLOCKS);
        hw.poke(DISPCNT, MODE_3 | SHOW_BG2);
        run_to(&mut hw, FRAME);
        hw
    }

    /// A bitmap with its mosaic bit: 4 × 3 blocks of their top-left pixel. Without the bit,
    /// `MOSAIC` changes nothing.
    #[test]
    fn a_bitmap_in_blocks() {
        for rendering in RENDERINGS {
            let hw = mode3_frame(rendering, BG_MOSAIC, ONE, 0);
            assert_screen(&hw, &format!("{rendering:?}: mosaic"), |x, y| pattern(x - x % 4, y - y % 3));
            let hw = mode3_frame(rendering, 0, ONE, 0);
            assert_screen(&hw, &format!("{rendering:?}: no mosaic bit"), pattern);
        }
    }

    /// Through the affine line: scrolled 10 across, each line 2 rows on (PD = 2). A block's
    /// lines all show its first line's row, `2 · (y - y % 3)`; its columns its left column's,
    /// `x - x % 4 + 10`; past the bitmap, the backdrop.
    #[test]
    fn affine_lines_in_blocks() {
        for rendering in RENDERINGS {
            let hw = mode3_frame(rendering, BG_MOSAIC, 2 * ONE, 10);
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                let (bx, by) = (x - x % 4 + 10, 2 * (y - y % 3));
                if bx < WIDTH && by < HEIGHT { pattern(bx, by) } else { BACKDROP_COLOR }
            });
        }
    }

    /// A text background scrolled (5, 7), with mosaic: screen blocks (not background ones),
    /// each showing the scrolled picture at its top-left screen pixel. Every map entry tile 1,
    /// in the bank `(tx + ty) % 16`; tile 1's indices `(x + 2y) % 15 + 1`.
    #[test]
    fn a_text_background_in_screen_blocks() {
        let index = |x: usize, y: usize| (x + 2 * y) % 15 + 1;
        let color = |entry: usize| (entry * 37 % 0x7BFF + 1) as u16;
        for rendering in RENDERINGS {
            let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
            for entry in 1..256 {
                hw.poke(BACKDROP + 2 * entry as u32, color(entry));
            }
            for y in 0..8 {
                for x in (0..8).step_by(4) {
                    let byte = |x: usize| (index(x, y) | index(x + 1, y) << 4) as u8;
                    hw.poke(VRAM + 32 + (y * 4 + x / 2) as u32, u16::from_le_bytes([byte(x), byte(x + 2)]));
                }
            }
            for ty in 0..32 {
                for tx in 0..32 {
                    hw.poke(VRAM + 0x8000 + ((ty * 32 + tx) * 2) as u32, 1 | (((tx + ty) % 16) as u16) << 12);
                }
            }
            hw.poke(BG0CNT, BG_MOSAIC | 16 << 8); // map at screen base 16, tiles at 0
            hw.poke(BG0HOFS, 5u16);
            hw.poke(BG0VOFS, 7u16);
            hw.poke(MOSAIC, BLOCKS);
            hw.poke(DISPCNT, MODE_0 | SHOW_BG0);
            run_to(&mut hw, FRAME);
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                let (bx, by) = ((x - x % 4 + 5) % 256, (y - y % 3 + 7) % 256);
                color(((bx / 8 + by / 8) % 16) * 16 + index(bx % 8, by % 8))
            });
        }
    }

    /// A sprite with its mosaic bit at (50, 20), 8 × 8, sprite blocks 4 × 4: each pixel shows
    /// the sprite at its block's top-left screen pixel. The block from x 48 starts left of the
    /// sprite, so x 50 and 51 are transparent (*verify*); 52–55 show column 2, 56 and 57
    /// column 6. Lines 20–23 show row 0, 24–27 row 4. A second sprite without the bit, at
    /// (100, 20), is unchanged.
    #[test]
    fn a_sprite_in_screen_blocks() {
        const OAM: u32 = 0x0700_0000;
        let index = |x: usize, y: usize| (x + 3 * y) % 15 + 1;
        let color = |entry: usize| (entry * 53 % 0x7BFF + 1) as u16;
        for rendering in RENDERINGS {
            let mut hw = Hardware::with_rendering(Timing::Scheduling, rendering);
            hw.poke(BACKDROP, BACKDROP_COLOR);
            for entry in 1..16 {
                hw.poke(BACKDROP + 0x200 + 2 * entry as u32, color(entry));
            }
            for y in 0..8 {
                for x in (0..8).step_by(4) {
                    let byte = |x: usize| (index(x, y) | index(x + 1, y) << 4) as u8;
                    hw.poke(VRAM + 0x1_0000 + 32 + (y * 4 + x / 2) as u32, u16::from_le_bytes([byte(x), byte(x + 2)]));
                }
            }
            for sprite in 0..128 {
                hw.poke(OAM + sprite * 8, 1u16 << 9); // disabled
            }
            for (sprite, (attribute_0, x)) in [(20 | OBJ_MOSAIC, 50u16), (20, 100)].into_iter().enumerate() {
                hw.poke(OAM + sprite as u32 * 8, attribute_0);
                hw.poke(OAM + sprite as u32 * 8 + 2, x);
                hw.poke(OAM + sprite as u32 * 8 + 4, 1u16);
            }
            hw.poke(MOSAIC, BLOCKS);
            hw.poke(DISPCNT, MODE_0 | SHOW_OBJ);
            run_to(&mut hw, 2 * FRAME); // sprites are drawn a line ahead: the second frame
            assert_screen(&hw, &format!("{rendering:?}"), |x, y| {
                if !(20..28).contains(&y) {
                    return BACKDROP_COLOR;
                }
                if (100..108).contains(&x) {
                    return color(index(x - 100, y - 20));
                }
                let (bx, by) = (x - x % 4, y - y % 4);
                if (50..58).contains(&x) && (50..58).contains(&bx) { color(index(bx - 50, by - 20)) } else { BACKDROP_COLOR }
            });
        }
    }
}
