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
