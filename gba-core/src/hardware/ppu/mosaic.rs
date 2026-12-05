//! Mosaic: each layer that turns it on (`BGnCNT` bit 6, a sprite's attribute 0 bit 12) shows
//! blocks, each the colour of its top-left pixel. Values from GBATEK ("LCD I/O Mosaic
//! Function"): "pixels 0-5 of each display row are colorized as pixel 0, pixels 6-11 as pixel
//! 6", so blocks are aligned to the screen. One block size for all backgrounds, one for all
//! sprites. See `design/ppu.md`, "Mosaic".

use crate::field::Field;

/// `MOSAIC`: the backgrounds' block width and height (bits 0–3, 4–7), the sprites' (8–11,
/// 12–15), each stored minus 1.
const BG_WIDTH: Field<u16> = Field::new(0, 4);
const BG_HEIGHT: Field<u16> = Field::new(4, 4);
const OBJ_WIDTH: Field<u16> = Field::new(8, 4);
const OBJ_HEIGHT: Field<u16> = Field::new(12, 4);

/// A block size, in pixels: 1–16 each way (1 × 1 is no visible mosaic).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub width: usize,
    pub height: usize,
}

impl Block {
    /// The block's top-left screen pixel for screen pixel `x`, `y`: the pixel it shows.
    pub fn origin(&self, x: usize, y: usize) -> (usize, usize) {
        (x - x % self.width, y - y % self.height)
    }

    /// How many lines into its block line `y` is.
    pub fn lines_in(&self, y: usize) -> usize {
        y % self.height
    }
}

/// The two block sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mosaic {
    pub backgrounds: Block,
    pub sprites: Block,
}

impl Mosaic {
    pub fn new(register: u16) -> Mosaic {
        let size = |field: Field<u16>| field.get(register) as usize + 1;
        Mosaic {
            backgrounds: Block { width: size(BG_WIDTH), height: size(BG_HEIGHT) },
            sprites: Block { width: size(OBJ_WIDTH), height: size(OBJ_HEIGHT) },
        }
    }
}

#[cfg(test)]
mod tests;
