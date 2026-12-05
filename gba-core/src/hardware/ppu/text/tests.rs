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
