//! The bitmap backgrounds (modes 3–5), all drawn as BG2. Values from GBATEK ("LCD VRAM Bitmap
//! BG Modes").
//!
//! "Bitmaps are implemented as BG2, with Rotation/Scaling support": each screen pixel shows
//! the bitmap pixel BG2's affine line maps it to (`affine.rs`), and "the outside of the
//! Bitmaps is always transparent" (no wrapping, whatever `BG2CNT` bit 13 says).
//!
//! The three modes differ only in size, in how a pixel is stored, and in how many frames
//! fit in VRAM (`BITMAPS`).

use super::affine::AffineLine;
use super::frame::{HEIGHT, WIDTH};
use super::{Ppu, Region};

/// How a bitmap pixel is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colors {
    /// A BGR555 colour, 2 bytes, with no transparent value of its own.
    Direct,
    /// A byte indexing the 256-colour background palette; 0 is transparent.
    Paletted,
}

/// One bitmap mode's layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub colors: Colors,
    /// Whether VRAM holds a second frame, at `SECOND_FRAME`, for `DISPCNT`'s frame select.
    pub two_frames: bool,
}

/// Modes 3, 4 and 5. GBATEK: mode 3 "occupies 75 KBytes ... not allowing to redraw an
/// invisible second frame"; mode 4 "occupies 37.5 KBytes, allowing two frames"; mode 5 is
/// mode 3 "cut down to 160x128", two frames in 40 KB each.
pub const MODE_3: Bitmap = Bitmap { width: WIDTH, height: HEIGHT, colors: Colors::Direct, two_frames: false };
pub const MODE_4: Bitmap = Bitmap { width: WIDTH, height: HEIGHT, colors: Colors::Paletted, two_frames: true };
pub const MODE_5: Bitmap = Bitmap { width: 160, height: 128, colors: Colors::Direct, two_frames: true };

/// Where frame 1 starts in VRAM (frame 0 at 0): 40 KB in, for modes 4 and 5 alike.
const SECOND_FRAME: usize = 0xA000;

impl Bitmap {
    /// Bytes per pixel: a colour, or a palette index.
    fn bytes_per_pixel(self) -> usize {
        match self.colors {
            Colors::Direct => size_of::<u16>(),
            Colors::Paletted => size_of::<u8>(),
        }
    }
}

// Each mode's frames fit in BG VRAM's 80 KB, and frame 1 starts past frame 0's end.
const _: () = assert!(MODE_3.width * MODE_3.height * 2 <= 80 * 1024);
const _: () = assert!(MODE_4.width * MODE_4.height <= SECOND_FRAME && MODE_5.width * MODE_5.height * 2 <= SECOND_FRAME);

impl Ppu {
    /// `bitmap`'s pixel at screen pixel `x` of `line`, showing frame `second_frame` (`DISPCNT`
    /// bit 4; a one-frame mode ignores it): `None` is transparent where it maps outside the bitmap
    /// or to palette index 0.
    pub(super) fn bitmap_pixel(&self, bitmap: Bitmap, second_frame: bool, line: &AffineLine, x: usize) -> Option<u16> {
        let (bitmap_x, bitmap_y) = line.at(x);
        let (bitmap_x, bitmap_y) = (usize::try_from(bitmap_x).ok()?, usize::try_from(bitmap_y).ok()?);
        if bitmap_x >= bitmap.width || bitmap_y >= bitmap.height {
            return None;
        }
        let frame = if bitmap.two_frames && second_frame { SECOND_FRAME } else { 0 };
        let offset = (frame + (bitmap_y * bitmap.width + bitmap_x) * bitmap.bytes_per_pixel()) as u32;
        match bitmap.colors {
            Colors::Direct => Some(self.video.read(Region::Vram, offset)),
            Colors::Paletted => {
                let index: u8 = self.video.read(Region::Vram, offset);
                // Background palette entry `index`, 2 bytes each from palette RAM's start.
                (index != 0).then(|| self.video.read(Region::Palette, index as u32 * size_of::<u16>() as u32))
            }
        }
    }
}

#[cfg(test)]
mod tests;
