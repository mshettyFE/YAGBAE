//! Affine tiled backgrounds (mode 1's BG2, mode 2's BG2 and BG3): tiles laid out by a map,
//! like the text backgrounds, reached through an affine line (`affine.rs`), like the bitmap
//! modes. Values from GBATEK ("LCD I/O BG Control", "LCD VRAM BG Screen Data Format (BG
//! Map)").
//!

use super::affine::AffineLine;
use super::text::{MapPosition, TILE_SIZE, character_base, screen_base};
use super::{Ppu, Region};
use crate::field::Field;

/// `BGnCNT` bit 13, "Display Area Overflow": 0 transparent outside the map, 1 wraparound.
const WRAP: Field<u16> = Field::bit(13);
/// `BGnCNT` bits 14–15: the size, 0–3, for `SMALLEST << size` pixels square.
const SIZE: Field<u16> = Field::new(14, 2);
/// Size 0: 128 × 128 pixels (16 × 16 tiles).
const SMALLEST: usize = 128;
/// Bytes in a map entry: the tile number.
const ENTRY_BYTES: usize = size_of::<u8>();
/// A tile's bytes: 8 × 8 pixels of 8 bits (256 colours).
const TILE_BYTES: usize = TILE_SIZE * TILE_SIZE;

/// One affine tiled background's setup, from its `BGnCNT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AffineBackground {
    /// VRAM offset of its tiles.
    pub character_base: usize,
    /// VRAM offset of its map.
    pub screen_base: usize,
    /// Its side, in pixels: 128, 256, 512 or 1024.
    pub size: usize,
    /// Whether positions outside the map wrap around (or are transparent).
    pub wrap: bool,
}

impl AffineBackground {
    pub fn new(bgcnt: u16) -> AffineBackground {
        AffineBackground {
            character_base: character_base(bgcnt),
            screen_base: screen_base(bgcnt),
            size: SMALLEST << SIZE.get(bgcnt),
            wrap: WRAP.flag(bgcnt),
        }
    }

    /// Where background position (`bx`, `by`)  lands: its
    /// map entry and position in the tile, or `None` when it's outside the map and the map
    /// doesn't wrap (transparent).
    pub fn map_position(&self, (bx, by): (i32, i32)) -> Option<MapPosition> {
        let (bx, by) = if self.wrap {
            let mask = self.size as i32 - 1;
            (bx & mask, by & mask)
        } else {
            (bx, by)
        };
        let (bx, by) = (usize::try_from(bx).ok()?, usize::try_from(by).ok()?);
        if bx >= self.size || by >= self.size {
            return None;
        }
        let tiles_across = self.size / TILE_SIZE;
        let tile = (by / TILE_SIZE) * tiles_across + bx / TILE_SIZE;
        Some(MapPosition { entry: self.screen_base + tile * ENTRY_BYTES, in_tile: (bx % TILE_SIZE, by % TILE_SIZE) })
    }

    /// VRAM offset of tile `tile`'s pixel `x`, `y`: 64 bytes a tile, 8 a row, a byte a pixel.
    /// *Verify*: past background VRAM's 64 KB, what hardware reads (as for text).
    pub fn tile_pixel(&self, tile: u8, (x, y): (usize, usize)) -> usize {
        self.character_base + tile as usize * TILE_BYTES + y * TILE_SIZE + x
    }
}

/// The background palette entry colour index `index` shows: itself, or `None` for 0
/// (transparent).
pub fn palette_entry(index: u8) -> Option<u16> {
    (index != 0).then_some(index as u16)
}

impl Ppu {
    /// Affine tiled background `background`'s pixel at screen pixel `x` of `line` 
    /// the map entry the line maps it to, that tile's pixel, and its background palette
    /// colour; or `None` where it's transparent (outside a map that doesn't wrap, or colour
    /// index 0).
    pub(super) fn affine_tile_pixel(&self, background: &AffineBackground, line: &AffineLine, x: usize) -> Option<u16> {
        let position = background.map_position(line.at(x))?;
        let tile: u8 = self.video.read(Region::Vram, position.entry as u32);
        let index: u8 = self.video.read(Region::Vram, background.tile_pixel(tile, position.in_tile) as u32);
        let entry = palette_entry(index)?;
        Some(self.video.read(Region::Palette, entry as u32 * size_of::<u16>() as u32))
    }
}

#[cfg(test)]
mod tests;
