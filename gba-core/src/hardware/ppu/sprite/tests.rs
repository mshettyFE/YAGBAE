//! OAM decoding and the line's queue, on plain values. Attribute values composed by hand from
//! GBATEK's layouts (the bit arithmetic in the comments), not from `sprite.rs`'s fields.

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
