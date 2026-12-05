//! The sprite stage: OAM's 128 sprites (OBJs), and which of them each line draws. Values from
//! GBATEK ("LCD OBJ - OAM Attributes", "LCD OBJ - Overview"). See `design/ppu.md`, "The sprite
//! stage".
//!
//! So far pure decoding and the line's queue: an OAM entry's fields, which lines a sprite
//! covers and what it costs, and the walk choosing a line's sprites within the cycle budget.
//! Drawing them comes next.

use super::text::TileColors;
use crate::field::Field;

/// Sprites in OAM.
pub const SPRITES: usize = 128;

/// Attribute 0.
const Y: Field<u16> = Field::new(0, 8);
const AFFINE: Field<u16> = Field::bit(8);
/// Affine: double size. Not affine: disabled (not displayed).
const DOUBLE_SIZE_OR_DISABLED: Field<u16> = Field::bit(9);
const MODE: Field<u16> = Field::new(10, 2);
const MOSAIC: Field<u16> = Field::bit(12);
const COLORS: Field<u16> = Field::bit(13);
const SHAPE: Field<u16> = Field::new(14, 2);
/// Attribute 1.
const X: Field<u16> = Field::new(0, 9);
const PARAMETER_GROUP: Field<u16> = Field::new(9, 5);
const HORIZONTAL_FLIP: Field<u16> = Field::bit(12);
const VERTICAL_FLIP: Field<u16> = Field::bit(13);
const SIZE: Field<u16> = Field::new(14, 2);
/// Attribute 2.
const TILE: Field<u16> = Field::new(0, 10);
const PRIORITY: Field<u16> = Field::new(10, 2);
const PALETTE: Field<u16> = Field::new(12, 4);

/// X is 9 bits: 0–255 as they are, 256–511 the negatives -256..-1.
const X_RANGE: i16 = 1 << 9;
const X_NEGATIVE_FROM: i16 = 1 << 8;
/// Y is 8 bits, counting to 255 and wrapping: a sprite reaching past here starts above the
/// screen instead.
const Y_RANGE: i32 = 1 << 8;

/// Width × height by shape (square, wide, tall) and size (0–3). GBATEK's table.
const SIZES: [[(usize, usize); 4]; 3] = [
    [(8, 8), (16, 16), (32, 32), (64, 64)],
    [(16, 8), (32, 8), (32, 16), (64, 32)],
    [(8, 16), (8, 32), (16, 32), (32, 64)],
];

/// The OBJ cycles a line has for sprites (GBATEK: "304*4-6", or "240*4-6" with `DISPCNT`
/// bit 5, "H-Blank Interval Free", which gives HBlank up to OAM access).
const CYCLES: u32 = 304 * 4 - 6;
const CYCLES_HBLANK_FREE: u32 = 240 * 4 - 6;
/// An affine sprite's cost: a fixed 10, plus 2 a pixel of its (bounding) width.
const AFFINE_SETUP_CYCLES: u32 = 10;
const AFFINE_CYCLES_PER_PIXEL: u32 = 2;

/// How a sprite is drawn (attribute 0, bits 10–11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    /// Always alpha blending's first target, whatever `BLDCNT` says.
    SemiTransparent,
    /// Not drawn: its opaque pixels mark the OBJ window instead.
    Window,
    /// GBATEK: "Prohibited". *Verify* what hardware does; drawn as normal here.
    Prohibited,
}

/// How a sprite's pixels map to the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    /// Drawn as is, mirrored or not.
    Flips { horizontal: bool, vertical: bool },
    /// Through one of the 32 affine parameter groups; double size draws it in a box twice as
    /// wide and tall (room to rotate without clipping).
    Affine { group: u8, double_size: bool },
}

/// One OAM entry, decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sprite {
    /// The top edge, 0–255 (see `covers_line` for the wrap).
    pub y: u8,
    /// The left edge, -256..255.
    pub x: i16,
    pub transform: Transform,
    /// Not affine and attribute 0 bit 9 set: not displayed.
    pub disabled: bool,
    pub mode: Mode,
    pub mosaic: bool,
    pub colors: TileColors,
    /// Width and height in pixels, or `None` for the prohibited shape (*verify* what hardware
    /// does; not displayed here).
    pub size: Option<(usize, usize)>,
    pub tile: u16,
    pub priority: u8,
    /// The 16-colour palette (unused with 256 colours).
    pub palette: u8,
}

impl Sprite {
    /// Decode an OAM entry's three attributes.
    pub fn new(attribute_0: u16, attribute_1: u16, attribute_2: u16) -> Sprite {
        let affine = AFFINE.flag(attribute_0);
        let bit_9 = DOUBLE_SIZE_OR_DISABLED.flag(attribute_0);
        let x = X.get(attribute_1) as i16;
        Sprite {
            y: Y.get(attribute_0) as u8,
            x: if x >= X_NEGATIVE_FROM { x - X_RANGE } else { x },
            transform: if affine {
                Transform::Affine { group: PARAMETER_GROUP.get(attribute_1) as u8, double_size: bit_9 }
            } else {
                Transform::Flips { horizontal: HORIZONTAL_FLIP.flag(attribute_1), vertical: VERTICAL_FLIP.flag(attribute_1) }
            },
            disabled: !affine && bit_9,
            mode: [Mode::Normal, Mode::SemiTransparent, Mode::Window, Mode::Prohibited][MODE.get(attribute_0) as usize],
            mosaic: MOSAIC.flag(attribute_0),
            colors: if COLORS.flag(attribute_0) { TileColors::TwoFiftySix } else { TileColors::Sixteen },
            size: SIZES.get(SHAPE.get(attribute_0) as usize).map(|sizes| sizes[SIZE.get(attribute_1) as usize]),
            tile: TILE.get(attribute_2),
            priority: PRIORITY.get(attribute_2) as u8,
            palette: PALETTE.get(attribute_2) as u8,
        }
    }

    /// Whether it's displayed at all: not disabled, and a shape that exists.
    pub fn shown(&self) -> bool {
        !self.disabled && self.size.is_some()
    }

    /// The box it's drawn in: its size, doubled each way for double size. `None` for the
    /// prohibited shape.
    pub fn bounds(&self) -> Option<(usize, usize)> {
        let (width, height) = self.size?;
        Some(match self.transform {
            Transform::Affine { double_size: true, .. } => (2 * width, 2 * height),
            _ => (width, height),
        })
    }

    /// Whether its box covers `line`. Its top is Y, unless the box would reach past 256: then
    /// it starts Y - 256, above the screen ("treated as at Y>-128 ... NOT displayed at the
    /// bottom").
    pub fn covers_line(&self, line: usize) -> bool {
        let Some((_, height)) = self.bounds() else { return false };
        let (height, line) = (height as i32, line as i32);
        let top = if self.y as i32 + height > Y_RANGE { self.y as i32 - Y_RANGE } else { self.y as i32 };
        (top..top + height).contains(&line)
    }

    /// The OBJ cycles it takes on a line it's drawn on: its box's width, or 10 plus twice that
    /// if affine. The whole width, however much is off screen ("area clipped" doesn't
    /// refund).
    pub fn cost(&self) -> u32 {
        let Some((width, _)) = self.bounds() else { return 0 };
        match self.transform {
            Transform::Flips { .. } => width as u32,
            Transform::Affine { .. } => AFFINE_SETUP_CYCLES + AFFINE_CYCLES_PER_PIXEL * width as u32,
        }
    }
}

/// The OBJ cycles a line has: fewer with `DISPCNT` bit 5 ("H-Blank Interval Free").
pub fn line_budget(hblank_free: bool) -> u32 {
    if hblank_free { CYCLES_HBLANK_FREE } else { CYCLES }
}

/// The sprites a line draws: OAM indices, in OAM order. At most all 128, so kept inline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineSprites {
    /// The first `len` are the line's sprites; the rest are filler, never read.
    indices: [u8; SPRITES],
    len: usize,
}

impl LineSprites {
    pub fn as_slice(&self) -> &[u8] {
        &self.indices[..self.len]
    }
}

/// Walk OAM in index order and queue the sprites `line` draws: those shown and covering it,
/// each charged its cost, until `budget` runs out. GBATEK: the budget is shared in OAM order
/// ("OBJ0 has highest priority"), and a sprite costs its full width wherever it is (a parked
/// off-screen sprite still uses it up).
///
/// *Verify*: sprites not shown or not on the line cost nothing here (GBATEK leaves it open);
/// the first sprite whose cost no longer fits isn't drawn, and the walk stops there (hardware
/// may draw part of it).
pub fn line_sprites(sprites: &[Sprite; SPRITES], line: usize, budget: u32) -> LineSprites {
    let mut queue = LineSprites { indices: [0; SPRITES], len: 0 };
    let mut left = budget;
    for (index, sprite) in sprites.iter().enumerate() {
        if !sprite.shown() || !sprite.covers_line(line) {
            continue;
        }
        let Some(rest) = left.checked_sub(sprite.cost()) else { break };
        left = rest;
        queue.indices[queue.len] = index as u8;
        queue.len += 1;
    }
    queue
}

#[cfg(test)]
mod tests;
