//! The bitmap backgrounds (modes 3–5), all drawn as BG2. Values from GBATEK ("LCD VRAM Bitmap
//! BG Modes").
//!
//! Mode 3 only so far. "Bitmaps are implemented as BG2, with Rotation/Scaling support": each
//! screen pixel shows the bitmap pixel BG2's affine line maps it to (`affine.rs`), and "the
//! outside of the Bitmaps is always transparent" (no wrapping, whatever `BG2CNT` bit 13 says).

use super::affine::AffineLine;
use super::frame::{HEIGHT, WIDTH};
use super::{Ppu, Region};

/// Mode 3's bitmap: 240 × 160, the screen's own size.
const MODE3_WIDTH: usize = WIDTH;
const MODE3_HEIGHT: usize = HEIGHT;
/// Bytes per mode 3 pixel: one BGR555 colour.
const MODE3_BYTES_PER_PIXEL: usize = size_of::<u16>();

impl Ppu {
    /// Mode 3's pixel at screen pixel `x` of `line``. None` is (transparent)
    /// where it maps outside the bitmap.
    pub(super) fn mode3_pixel(&self, line: &AffineLine, x: usize) -> Option<u16> {
        let (bitmap_x, bitmap_y) = line.at(x);
        let (bitmap_x, bitmap_y) = (usize::try_from(bitmap_x).ok()?, usize::try_from(bitmap_y).ok()?);
        if bitmap_x >= MODE3_WIDTH || bitmap_y >= MODE3_HEIGHT {
            return None;
        }
        let offset = (bitmap_y * MODE3_WIDTH + bitmap_x) * MODE3_BYTES_PER_PIXEL;
        Some(self.video.read(Region::Vram, offset as u32))
    }
}

#[cfg(test)]
mod tests;
