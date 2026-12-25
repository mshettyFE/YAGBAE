//! Text backgrounds (mode 0's BG0–BG3, mode 1's BG0–BG1): 8 × 8 tiles laid out by a map.
//! Values from GBATEK ("LCD I/O BG Control", "LCD I/O BG Scrolling", "LCD VRAM Character
//! Data", "LCD VRAM BG Screen Data Format (BG Map)").
//!
//! Pure decoding and address arithmetic only, on plain values: a pixel's way from the screen
//! to its map entry, its tile's byte, and its palette entry. Reading VRAM and the palette is
//! the layer on top.

use super::registers::{bgcnt, hofs, vofs};
use super::{Ppu, Region};
use crate::field::Field;

/// A tile's side, in pixels.
pub const TILE_SIZE: usize = 8;
/// A map block's side, in tiles: 32 × 32 tiles, 256 × 256 pixels.
const BLOCK_TILES: usize = 32;
/// Bytes in a map entry, and in a map block.
const ENTRY_BYTES: usize = size_of::<u16>();
const BLOCK_BYTES: usize = BLOCK_TILES * BLOCK_TILES * ENTRY_BYTES;
const _: () = assert!(BLOCK_BYTES == 2 * 1024, "GBATEK: 400h entries = 800h bytes");

/// `BGnCNT`'s fields a text background uses (bits 0–1, the priority, are the compositor's).
const CHARACTER_BASE: Field<u16> = Field::new(2, 2);
const COLORS: Field<u16> = Field::bit(7);
const SCREEN_BASE: Field<u16> = Field::new(8, 5);
/// The size (bits 14–15, 0–3) is two flags: bit 14 doubles the width to two blocks, bit 15
/// the height. So 0: 256 × 256, 1: 512 × 256, 2: 256 × 512, 3: 512 × 512.
const TWO_BLOCKS_ACROSS: Field<u16> = Field::bit(14);
const TWO_BLOCKS_DOWN: Field<u16> = Field::bit(15);
/// The steps the bases come in.
const CHARACTER_BASE_STEP: usize = 16 * 1024;
const SCREEN_BASE_STEP: usize = 2 * 1024;

/// `BGnCNT`'s character base, as a VRAM offset: where the background's tiles start. The same
/// for text and affine backgrounds.
pub fn character_base(bgcnt: u16) -> usize {
    CHARACTER_BASE.get(bgcnt) as usize * CHARACTER_BASE_STEP
}

/// `BGnCNT`'s screen base, as a VRAM offset: where the background's map starts. The same for
/// text and affine backgrounds.
pub fn screen_base(bgcnt: u16) -> usize {
    SCREEN_BASE.get(bgcnt) as usize * SCREEN_BASE_STEP
}

/// A map entry's fields.
const TILE_NUMBER: Field<u16> = Field::new(0, 10);
const HORIZONTAL_FLIP: Field<u16> = Field::bit(10);
const VERTICAL_FLIP: Field<u16> = Field::bit(11);
const PALETTE_NUMBER: Field<u16> = Field::new(12, 4);

/// Colours in one of the sixteen palettes of 16-colour mode.
const PALETTE_BANK_COLORS: u16 = 16;
/// A 4-bit pixel's half of its byte: the left pixel low, the right one high.
const LEFT_PIXEL: Field<u8> = Field::new(0, 4);
const RIGHT_PIXEL: Field<u8> = Field::new(4, 4);

/// How a tile's pixels are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileColors {
    /// 4 bits a pixel, indexing one of 16 palettes of 16 colours (the map entry picks it).
    Sixteen,
    /// 8 bits a pixel, indexing the one 256-colour palette.
    TwoFiftySix,
}

impl TileColors {
    /// Bits per pixel, and so bytes per tile and per tile row.
    fn bits_per_pixel(self) -> usize {
        match self {
            TileColors::Sixteen => 4,
            TileColors::TwoFiftySix => 8,
        }
    }

    pub fn tile_bytes(self) -> usize {
        TILE_SIZE * TILE_SIZE * self.bits_per_pixel() / u8::BITS as usize
    }

    pub fn row_bytes(self) -> usize {
        TILE_SIZE * self.bits_per_pixel() / u8::BITS as usize
    }
}

/// One text background's setup, from its `BGnCNT` and scroll registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextBackground {
    /// VRAM offset of its tiles.
    pub character_base: usize,
    /// VRAM offset of its map (block SC0).
    pub screen_base: usize,
    pub colors: TileColors,
    /// Its size in map blocks, across and down: 1 or 2 each.
    pub blocks: (usize, usize),
    /// `BGnHOFS`, `BGnVOFS`: the background position at the screen's top left.
    pub scroll: (usize, usize),
}

/// Where a screen pixel lands in the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapPosition {
    /// VRAM offset of the map entry.
    pub entry: usize,
    /// The pixel's position in the tile, before any flip: 0–7 each.
    pub in_tile: (usize, usize),
}

impl TextBackground {
    /// Decode `bgcnt` and the scroll registers.
    pub fn new(bgcnt: u16, horizontal_offset: u16, vertical_offset: u16) -> TextBackground {
        let blocks = |two: Field<u16>| if two.flag(bgcnt) { 2 } else { 1 };
        TextBackground {
            character_base: character_base(bgcnt),
            screen_base: screen_base(bgcnt),
            colors: if COLORS.flag(bgcnt) { TileColors::TwoFiftySix } else { TileColors::Sixteen },
            blocks: (blocks(TWO_BLOCKS_ACROSS), blocks(TWO_BLOCKS_DOWN)),
            scroll: (horizontal_offset as usize, vertical_offset as usize),
        }
    }

    /// The background's size in pixels.
    pub fn size(&self) -> (usize, usize) {
        let block_pixels = BLOCK_TILES * TILE_SIZE;
        (self.blocks.0 * block_pixels, self.blocks.1 * block_pixels)
    }

    /// Where screen pixel `x`, `y` lands: scrolled, wrapped to the background's size, then
    /// split into map block, tile and pixel in the tile.
    pub fn map_position(&self, x: usize, y: usize) -> MapPosition {
        let (width, height) = self.size();
        // A background is one or two 256-pixel blocks each way, so its size is always a power of
        // two and wrapping is a mask rather than a division.
        debug_assert!(width.is_power_of_two() && height.is_power_of_two());
        let (bg_x, bg_y) = ((x + self.scroll.0) & (width - 1), (y + self.scroll.1) & (height - 1));
        self.map_position_at(bg_x, bg_y)
    }

    /// Assumes already-wrapped background coordinates `bg_x`, `bg_y`
    /// `map_position` wraps and calls this; the row cache (`fill_row`) has already wrapped.
    fn map_position_at(&self, bg_x: usize, bg_y: usize) -> MapPosition {
        let (tile_x, tile_y) = (bg_x / TILE_SIZE, bg_y / TILE_SIZE);
        // Blocks row by row: SC0 SC1 above SC2 SC3 (two down with one across is SC0 above SC1).
        let block = (tile_y / BLOCK_TILES) * self.blocks.0 + tile_x / BLOCK_TILES;
        let in_block = (tile_y % BLOCK_TILES) * BLOCK_TILES + tile_x % BLOCK_TILES;
        MapPosition { entry: self.screen_base + block * BLOCK_BYTES + in_block * ENTRY_BYTES, in_tile: (bg_x % TILE_SIZE, bg_y % TILE_SIZE) }
    }

    /// Where tile `tile`'s pixel `x`, `y` (after flips) is stored: the byte's VRAM offset, and
    /// in 16-colour mode which half of it ("the lower 4 bits define the color for the left
    /// (!) dot").
    pub fn tile_pixel(&self, tile: u16, (x, y): (usize, usize)) -> TilePixel {
        let row = self.character_base + tile as usize * self.colors.tile_bytes() + y * self.colors.row_bytes();
        match self.colors {
            TileColors::Sixteen => TilePixel { byte: row + x / 2, half: Some(if x % 2 == 0 { Half::Low } else { Half::High }) },
            TileColors::TwoFiftySix => TilePixel { byte: row + x, half: None },
        }
    }
}

/// Which half of a byte holds a 4-bit pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Half {
    Low,
    High,
}

/// Where a tile pixel's colour index is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TilePixel {
    /// VRAM offset of the byte. *Verify*: past background VRAM's 64 KB (character base 3, high
    /// tile numbers), what hardware reads; not handled here.
    pub byte: usize,
    /// The half holding it (16 colours), or `None` (256: the whole byte).
    pub half: Option<Half>,
}

impl TilePixel {
    /// The colour index in `byte`, the value stored at `self.byte`.
    pub fn index(&self, byte: u8) -> u8 {
        match self.half {
            Some(Half::Low) => LEFT_PIXEL.get(byte),
            Some(Half::High) => RIGHT_PIXEL.get(byte),
            None => byte,
        }
    }
}

/// A text map entry, decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapEntry {
    pub tile: u16,
    pub horizontal_flip: bool,
    pub vertical_flip: bool,
    /// The 16-colour palette (unused in 256-colour mode).
    pub palette: u16,
}

impl MapEntry {
    pub fn new(entry: u16) -> MapEntry {
        MapEntry {
            tile: TILE_NUMBER.get(entry),
            horizontal_flip: HORIZONTAL_FLIP.flag(entry),
            vertical_flip: VERTICAL_FLIP.flag(entry),
            palette: PALETTE_NUMBER.get(entry),
        }
    }

    /// The tile pixel to read for position `x`, `y` in the tile: mirrored by the flips.
    pub fn flipped(&self, (x, y): (usize, usize)) -> (usize, usize) {
        let last = TILE_SIZE - 1;
        (if self.horizontal_flip { last - x } else { x }, if self.vertical_flip { last - y } else { y })
    }

    /// The background palette entry colour index `index` shows, or `None` for index 0
    /// (transparent, in every palette): `palette · 16 + index` with 16 colours, `index` with
    /// 256.
    pub fn palette_entry(&self, colors: TileColors, index: u8) -> Option<u16> {
        if index == 0 {
            return None;
        }
        Some(match colors {
            TileColors::Sixteen => self.palette * PALETTE_BANK_COLORS + index as u16,
            TileColors::TwoFiftySix => index as u16,
        })
    }
}

/// A text tile row decoded: one map entry's tile, with its eight pixels as background palette
/// colours in screen order (flips applied; `None` transparent), and the wrapped line and tile
/// column it belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct TextRow {
    /// Whether `colors` holds a fetched row; a fresh cache isn't valid yet.
    valid: bool,
    /// The wrapped background line and tile column: a mismatch makes the cache stale.
    bg_y: usize,
    tile_x: usize,
    /// The row's pixels, screen order: the palette colour shown, or `None` transparent.
    colors: [Option<u16>; TILE_SIZE],
}

impl TextRow {
    /// Make this the tile row that background position `bg_x`, `bg_y` (already wrapped) falls
    /// in, fetching it if the cached row isn't it.
    pub(super) fn prepare(&mut self, ppu: &Ppu, background: &TextBackground, bg_x: usize, bg_y: usize) {
        let tile_x = bg_x / TILE_SIZE;
        if !self.valid || self.bg_y != bg_y || self.tile_x != tile_x {
            *self = ppu.fill_row(background, bg_x, bg_y);
        }
    }

    /// The colour at in-tile x `in_tile` (0..`TILE_SIZE`) of the prepared row.
    pub(super) fn at(&self, in_tile: usize) -> Option<u16> {
        self.colors[in_tile]
    }
}

impl Ppu {
    /// Text background `bg`'s visible tiles: one per 8×8 screen cell, 30 across and 20 down,
    /// sampled at the cell's top-left pixel (so `SCX`/`SCY` place it). `None` when `bg` isn't a
    /// text background in the current mode. No side effects: it reads VRAM and the registers,
    /// not the drawn picture.
    pub(crate) fn text_tiles(&self, bg: usize) -> Option<Vec<[u16; 30]>> {
        if !self.is_text_background(bg) {
            return None;
        }
        let background = TextBackground::new(self.lcd.stored(bgcnt(bg)), self.lcd.stored(hofs(bg)), self.lcd.stored(vofs(bg)));
        Some(
            (0..20)
                .map(|y| {
                    std::array::from_fn(|x| {
                        let position = background.map_position(x * TILE_SIZE, y * TILE_SIZE);
                        MapEntry::new(self.video.read(Region::Vram, position.entry as u32)).tile
                    })
                })
                .collect(),
        )
    }

    /// Text background `background`'s pixel at screen `x`, `y`: its tile row's cached colours
    /// , or `None` where it's transparent (colour index 0).
    pub(super) fn text_pixel(&self, background: &TextBackground, x: usize, y: usize, row: &mut TextRow) -> Option<u16> {
        let (width, height) = background.size();
        let (bg_x, bg_y) = ((x + background.scroll.0) & (width - 1), (y + background.scroll.1) & (height - 1));
        row.prepare(self, background, bg_x, bg_y);
        row.at(bg_x % TILE_SIZE)
    }

    /// Fetch the tile row `bg_x`, `bg_y` (already wrapped) falls in
    pub(super) fn fill_row(&self, background: &TextBackground, bg_x: usize, bg_y: usize) -> TextRow {
        let position = background.map_position_at(bg_x, bg_y);
        let entry = MapEntry::new(self.video.read(Region::Vram, position.entry as u32));
        let mut colors = [None; TILE_SIZE];
        for (px, color) in colors.iter_mut().enumerate() {
            // Screen in-tile `px` reads the mirrored tile pixel (both flips applied).
            let pixel = background.tile_pixel(entry.tile, entry.flipped((px, position.in_tile.1)));
            let byte: u8 = self.video.read(Region::Vram, pixel.byte as u32);
            *color = entry
                .palette_entry(background.colors, pixel.index(byte))
                .map(|palette_entry| self.video.read(Region::Palette, palette_entry as u32 * size_of::<u16>() as u32));
        }
        TextRow { valid: true, bg_y, tile_x: bg_x / TILE_SIZE, colors }
    }
}

#[cfg(test)]
mod tests;
