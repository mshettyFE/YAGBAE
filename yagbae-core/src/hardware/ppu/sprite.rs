//! The sprite stage: OAM's 128 sprites (OBJs), and which of them each line draws. Values from
//! GBATEK ("LCD OBJ - OAM Attributes", "LCD OBJ - Overview").
//! Then drawing a line's sprites, regular and affine, into the line buffer the compositor
//! reads.

use super::affine::{FRACTION_BITS, parameter};
use super::frame::WIDTH;
use super::mosaic::Mosaic;
use super::registers::MOSAIC as MOSAIC_REGISTER;
use super::text::{Half, TILE_SIZE, TileColors, TilePixel};
use super::{Ppu, Region};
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
const SIZES: [[(usize, usize); 4]; 3] =
    [[(8, 8), (16, 16), (32, 32), (64, 64)], [(16, 8), (32, 8), (32, 16), (64, 32)], [(8, 16), (8, 32), (16, 32), (32, 64)]];

/// OBJ tiles: VRAM from 64 KB on, numbered in 32-byte steps (a 256-colour tile takes two
/// numbers), 1024 of them (*verify*: a number past the end; wrapped here).
const OBJ_TILES: usize = 0x10000;
const TILE_NUMBER_BYTES: usize = 32;
const TILE_NUMBERS: usize = 1024;
/// Two-dimensional mapping: the tiles form a sheet 32 numbers wide.
const SHEET_TILES: usize = 32;
/// Bitmap modes: "only tile numbers 512-1023 may be used ... tiles 0-511 are ignored".
const FIRST_BITMAP_MODE_TILE: usize = 512;
/// OAM: 8 bytes an entry, the three attributes first.
const OAM_ENTRY_BYTES: u32 = 8;
const ATTRIBUTE_BYTES: u32 = 2;
/// The affine parameter groups live in the entries' fourth halfwords: group `g`'s PA, PB, PC,
/// PD in entries 4g to 4g + 3 ("PA=07000006, PB=0700000E, PC=07000016, PD=0700001E").
const PARAMETER_OFFSET: u32 = 3 * ATTRIBUTE_BYTES;
const ENTRIES_PER_GROUP: u32 = 4;
/// `DISPCNT` bit 5, "H-Blank Interval Free" (the smaller budget, and the line drawn at
/// HBlank start); bit 6, one-dimensional tile mapping.
pub const HBLANK_FREE: Field<u16> = Field::bit(5);
const ONE_DIMENSIONAL: Field<u16> = Field::bit(6);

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

    /// Its box's top line: Y, unless the box would reach past 256; then Y - 256, above the
    /// screen ("treated as at Y>-128 ... NOT displayed at the bottom").
    pub fn top(&self) -> Option<i32> {
        let (_, height) = self.bounds()?;
        let y = self.y as i32;
        Some(if y + height as i32 > Y_RANGE { y - Y_RANGE } else { y })
    }

    /// Whether its box covers `line`.
    pub fn covers_line(&self, line: usize) -> bool {
        let (Some(top), Some((_, height))) = (self.top(), self.bounds()) else { return false };
        (top..top + height as i32).contains(&(line as i32))
    }

    /// Where its pixel `col`, `row` (within its size, after any flip) keeps its colour index,
    /// and the tile number it's in.
    pub fn pixel_at(&self, (col, row): (usize, usize), one_dimensional: bool) -> (TilePixel, usize) {
        let (width, _) = self.size.expect("only shown sprites are drawn");
        let numbers_per_tile = self.colors.tile_bytes() / TILE_NUMBER_BYTES;
        let (tile_x, tile_y) = (col / TILE_SIZE, row / TILE_SIZE);
        let tile = if one_dimensional {
            self.tile as usize + (tile_y * (width / TILE_SIZE) + tile_x) * numbers_per_tile
        } else {
            let first = if numbers_per_tile == 2 { self.tile as usize & !1 } else { self.tile as usize };
            first + tile_y * SHEET_TILES + tile_x * numbers_per_tile
        } % TILE_NUMBERS;
        let row_start = OBJ_TILES + tile * TILE_NUMBER_BYTES + (row % TILE_SIZE) * self.colors.row_bytes();
        let x = col % TILE_SIZE;
        let pixel = match self.colors {
            TileColors::Sixteen => TilePixel { byte: row_start + x / 2, half: Some(if x.is_multiple_of(2) { Half::Low } else { Half::High }) },
            TileColors::TwoFiftySix => TilePixel { byte: row_start + x, half: None },
        };
        (pixel, tile)
    }

    /// The OBJ palette entry colour index `index` shows, or `None` for 0 (transparent).
    pub fn palette_entry(&self, index: u8) -> Option<u16> {
        if index == 0 {
            return None;
        }
        Some(match self.colors {
            TileColors::Sixteen => self.palette as u16 * 16 + index as u16,
            TileColors::TwoFiftySix => index as u16,
        })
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
/// each charged its cost, until `budget` runs out.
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

/// Where an affine sprite's box pixel `ix`, `iy` samples the sprite: around the box's centre
/// by the matrix `[pa, pb, pc, pd]` (8.8, as for backgrounds), from the sprite's centre. `None`
/// outside the sprite: transparent. `bounds` is the box (the size doubled for double size).
pub fn affine_source((ix, iy): (usize, usize), size: (usize, usize), bounds: (usize, usize), [pa, pb, pc, pd]: [i32; 4]) -> Option<(usize, usize)> {
    let (dx, dy) = (ix as i32 - bounds.0 as i32 / 2, iy as i32 - bounds.1 as i32 / 2);
    let tx = ((pa * dx + pb * dy) >> FRACTION_BITS) + size.0 as i32 / 2;
    let ty = ((pc * dx + pd * dy) >> FRACTION_BITS) + size.1 as i32 / 2;
    let (tx, ty) = (usize::try_from(tx).ok()?, usize::try_from(ty).ok()?);
    (tx < size.0 && ty < size.1).then_some((tx, ty))
}

/// How a sprite's box pixels sample it, for one drawing: its flips, or its affine matrix.
#[derive(Clone, Copy)]
enum Sampling {
    Flips(bool, bool),
    Matrix([i32; 4]),
}

/// One pixel of the sprite line buffer.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObjPixel {
    /// The OBJ palette entry (0–255) shown here, or `None`: transparent. An entry, not a
    /// colour: the compositor reads the palette at the pixel's time, as for backgrounds.
    pub entry: Option<u16>,
    pub priority: u8,
    pub semi_transparent: bool,
    /// An OBJ window sprite's opaque pixel is here.
    pub window: bool,
}

/// The sprite line buffer: one line's sprites, drawn a line ahead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpriteLine(pub [ObjPixel; WIDTH]);

/// By hand: `WIDTH` is past the array lengths serde implements itself, and it's a tuple struct.
impl serde::Serialize for SpriteLine {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(self.0.as_slice(), serializer)
    }
}

impl<'de> serde::Deserialize<'de> for SpriteLine {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let items = <Vec<ObjPixel> as serde::Deserialize>::deserialize(deserializer)?;
        let array: [ObjPixel; WIDTH] = items.try_into().map_err(|_| <D::Error as serde::de::Error>::custom("SpriteLine: wrong length"))?;
        Ok(SpriteLine(array))
    }
}

/// Written by hand: `Default` isn't derived for arrays longer than 32.
impl Default for SpriteLine {
    fn default() -> SpriteLine {
        SpriteLine([ObjPixel::default(); WIDTH])
    }
}

/// The decoded OAM (128 `Sprite`s), reused across lines: OAM is usually written once a frame
/// (OAM DMA in VBlank), so decoding it once and draw from it as needed
#[derive(Clone, Debug, Default)]
pub(super) struct SpriteCache(Option<[Sprite; SPRITES]>);

impl SpriteCache {
    /// The decoded sprites, or `None` after a write to OAM (or before the first decode).
    pub(super) fn decoded(&self) -> Option<&[Sprite; SPRITES]> {
        self.0.as_ref()
    }

    /// Keep these decoded sprites until OAM changes.
    pub(super) fn store(&mut self, sprites: [Sprite; SPRITES]) {
        self.0 = Some(sprites);
    }

    /// OAM was written: the next line decodes it again.
    pub(super) fn invalidate(&mut self) {
        self.0 = None;
    }
}

// SpriteCache is derived, so it should not factor into equivalence of wrapping structs
impl PartialEq for SpriteCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl Eq for SpriteCache {}

impl Ppu {
    /// Draw `line`'s sprites into the sprite line buffer
    pub(super) fn draw_sprite_line(&mut self, line: usize, dispcnt: u16, bitmap_mode: bool) {
        // Decode OAM once and keep it until a write invalidates it (OAM changes rarely).
        if self.decoded_oam.decoded().is_none() {
            let oam: [Sprite; SPRITES] = std::array::from_fn(|index| {
                let attribute = |n: u32| self.video.read::<u16>(Region::Oam, index as u32 * OAM_ENTRY_BYTES + n * ATTRIBUTE_BYTES);
                Sprite::new(attribute(0), attribute(1), attribute(2))
            });
            self.decoded_oam.store(oam);
        }
        let oam = self.decoded_oam.decoded().expect("decoded above");
        let queue = line_sprites(oam, line, line_budget(HBLANK_FREE.flag(dispcnt)));
        let one_dimensional = ONE_DIMENSIONAL.flag(dispcnt);
        let mosaic = Mosaic::new(self.lcd.stored(MOSAIC_REGISTER)).sprites;
        let mut buffer = SpriteLine::default();
        for &index in queue.as_slice() {
            let sprite = &oam[index as usize];
            let (size, bounds, top) = (sprite.size.expect("queued sprites are shown"), sprite.bounds().expect("shown"), sprite.top().expect("shown"));
            // How the box's pixels sample the sprite: flipped or not, or through the affine
            // matrix (read once for the sprite).
            let sampling = match sprite.transform {
                Transform::Flips { horizontal, vertical } => Sampling::Flips(horizontal, vertical),
                Transform::Affine { group, .. } => Sampling::Matrix(std::array::from_fn(|n| {
                    let at = (group as u32 * ENTRIES_PER_GROUP + n as u32) * OAM_ENTRY_BYTES + PARAMETER_OFFSET;
                    parameter(self.video.read(Region::Oam, at))
                })),
            };
            let source = |(col, row): (usize, usize)| match sampling {
                Sampling::Flips(horizontal, vertical) => Some((if horizontal { size.0 - 1 - col } else { col }, if vertical { size.1 - 1 - row } else { row })),
                Sampling::Matrix(matrix) => affine_source((col, row), size, bounds, matrix),
            };
            // The box pixel screen pixel `x` shows: its own, or with mosaic the one at its
            // block's top-left screen pixel, `None` (transparent) if that's outside the box
            // (*verify*).
            let box_pixel = |x: usize| {
                let (x, y) = if sprite.mosaic { mosaic.origin(x, line) } else { (x, line) };
                let (col, row) = (x as i32 - sprite.x as i32, y as i32 - top);
                let inside = (0..bounds.0 as i32).contains(&col) && (0..bounds.1 as i32).contains(&row);
                inside.then_some((col as usize, row as usize))
            };
            for col in 0..bounds.0 {
                let Ok(x) = usize::try_from(sprite.x as i32 + col as i32) else { continue };
                if x >= WIDTH {
                    continue;
                }
                let Some(source) = box_pixel(x).and_then(source) else { continue };
                let (pixel, tile) = sprite.pixel_at(source, one_dimensional);
                if bitmap_mode && tile < FIRST_BITMAP_MODE_TILE {
                    continue;
                }
                let index = pixel.index(self.video.read(Region::Vram, pixel.byte as u32));
                let Some(entry) = sprite.palette_entry(index) else { continue };
                let shown = &mut buffer.0[x];
                match sprite.mode {
                    Mode::Window => shown.window = true,
                    // A lower index's opaque pixel already here wins.
                    _ if shown.entry.is_some() => {}
                    _ => {
                        let semi_transparent = sprite.mode == Mode::SemiTransparent;
                        *shown = ObjPixel { entry: Some(entry), priority: sprite.priority, semi_transparent, ..*shown };
                    }
                }
            }
        }
        self.sprite_line = buffer;
    }
}

#[cfg(test)]
mod tests;
