//! The bitmap backgrounds (modes 3–5), all drawn as BG2. Values from GBATEK ("LCD VRAM Bitmap
//! BG Modes").
//!
//! Mode 3 only so far, and at the identity mapping: screen pixel (x, y) shows bitmap pixel
//! (x, y). On hardware "Bitmaps are implemented as BG2, with Rotation/Scaling support". A game that scales,
//! scrolls or rotates its bitmap isn't drawn right until the affine step .

use super::frame::{HEIGHT, WIDTH};
use super::{Ppu, Region};

/// Mode 3's bitmap: 240 × 160, the screen's own size.
const MODE3_WIDTH: usize = WIDTH;
const MODE3_HEIGHT: usize = HEIGHT;
/// Bytes per mode 3 pixel: one BGR555 colour.
const MODE3_BYTES_PER_PIXEL: usize = size_of::<u16>();

impl Ppu {
    /// Mode 3's pixel at screen `x`, `y`: the colour stored for it in VRAM, row by row from
    /// the start (480 bytes a row). A direct colour, with no palette and no transparent value,
    /// so always opaque; bit 15 isn't colour (the frame drops it).
    pub(super) fn mode3_pixel(&self, x: usize, y: usize) -> u16 {
        debug_assert!(x < MODE3_WIDTH && y < MODE3_HEIGHT, "({x}, {y}) is outside mode 3's bitmap");
        let offset = (y * MODE3_WIDTH + x) * MODE3_BYTES_PER_PIXEL;
        self.video.read(Region::Vram, offset as u32)
    }
}

#[cfg(test)]
mod tests;
