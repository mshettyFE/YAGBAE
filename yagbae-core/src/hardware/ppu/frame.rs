//! The picture: one frame's 240 × 160 pixels, in the GBA's own colour format.
//!
//! Each pixel is BGR555, as the palette stores colours: red in bits 0–4, green 5–9, blue 10–14,
//! bit 15 unused. 
//!
//! Only storage and its read / write primitives so far: the renderer that fills it, the
//! finished-frame copy at VBlank, and the conversion to RGBA come later.

use std::fmt;

use super::{HBLANK_START_DOT, VBLANK_START_LINE};
use crate::field::Field;

/// Cycles per pixel: the PPU puts out one pixel every 4 cycles.
pub const CYCLES_PER_PIXEL: u32 = 4;
/// Visible pixels per line: the ones before HBlank.
pub const WIDTH: usize = (HBLANK_START_DOT / CYCLES_PER_PIXEL) as usize;
/// Visible lines: the ones before VBlank.
pub const HEIGHT: usize = VBLANK_START_LINE as usize;
const _: () = assert!(WIDTH == 240 && HEIGHT == 160);

const COLOR_CHANNEL_NUMBER: u32 = 3;
const COLOR_CHANNEL_WIDTH: u32 = 5;

/// The bits of a BGR555 colour. Bit 15 isn't part of the colour (the
/// palette can store it; the PPU ignores it).
pub const COLOR_BITS: u16 = Field::<u16>::new(0, COLOR_CHANNEL_NUMBER * COLOR_CHANNEL_WIDTH).mask();
const _: () = assert!(COLOR_BITS == 0x7FFF);

/// One frame's pixels, row by row from the top left: `WIDTH × HEIGHT` BGR555 colours. All black
/// (0) when made.
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Eq)]
pub struct Frame {
    /// On the heap: 76.8 KB, too big to move around inline with the PPU (and every `Gba` clone).
    #[serde(with = "crate::save::boxed_array")]
    pixels: Box<[u16; WIDTH * HEIGHT]>,
}

impl Default for Frame {
    fn default() -> Frame {
        let pixels = vec![0; WIDTH * HEIGHT].into_boxed_slice();
        Frame { pixels: pixels.try_into().expect("the vector has WIDTH * HEIGHT pixels") }
    }
}

impl Frame {
    /// The colour at `x`, `y` (from the top left). Panics outside the frame.
    pub fn pixel(&self, x: usize, y: usize) -> u16 {
        self.pixels[index(x, y)]
    }

    /// Set the colour at `x`, `y`. Bit 15 is dropped, so frames that look the same compare
    /// equal whatever the palette held there. Panics outside the frame.
    pub fn set_pixel(&mut self, x: usize, y: usize, color: u16) {
        self.pixels[index(x, y)] = color & COLOR_BITS;
    }

    /// Line `y`'s pixels, left to right. Panics past the last line.
    pub fn line(&self, y: usize) -> &[u16] {
        let start = index(0, y);
        &self.pixels[start..start + WIDTH]
    }

    /// Every pixel, row by row from the top left.
    pub fn pixels(&self) -> &[u16] {
        &self.pixels[..]
    }

    /// A BGR555 colour (red in bits 0–4, green 5–9, blue 10–14) as 8-bit RGB: each 5-bit channel
    /// widened by repeating its top bits, so 0 stays 0 and 31 becomes 255.
    pub const fn rgb8(bgr555: u16) -> [u8; 3] {
        let r = (bgr555 & 0x1F) as u8;
        let g = ((bgr555 >> 5) & 0x1F) as u8;
        let b = ((bgr555 >> 10) & 0x1F) as u8;
        [r << 3 | r >> 2, g << 3 | g >> 2, b << 3 | b >> 2]
    }
}

/// Where pixel `x`, `y` is in the buffer. Checks `x` (an `x` past the line would otherwise land
/// on the next line); the slice index checks `y`.
fn index(x: usize, y: usize) -> usize {
    assert!(x < WIDTH && y < HEIGHT, "pixel ({x}, {y}) is outside the {WIDTH} × {HEIGHT} frame");
    y * WIDTH + x
}

/// Short: a failed comparison printing 38,400 numbers helps no one. Compare `line`s or
/// `pixel`s to find where two frames differ.
impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let lit = self.pixels.iter().filter(|&&color| color != 0).count();
        write!(f, "Frame({WIDTH} × {HEIGHT}, {lit} pixels not black)")
    }
}

#[cfg(test)]
mod tests;
