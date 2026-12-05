use super::compositor::{Candidate, LOWEST_PRIORITY, Layer, top_two};
use super::frame::{CYCLES_PER_PIXEL, WIDTH};
use super::{Ppu, Region, Rendering, VBLANK_START_LINE};

/// Palette RAM offset of the backdrop colour: background palette entry 0.
const BACKDROP: u32 = 0;

impl Ppu {
    /// The per-pixel driver: the next pixel of the line has had its time, so draw it from the
    /// state as it is now (on a visible line), and move on.
    pub(super) fn draw_next_pixel(&mut self) {
        if self.vcount < VBLANK_START_LINE {
            self.draw(self.pixels_drawn, self.pixels_drawn + 1);
        }
        self.pixels_drawn += 1;
    }

    /// The catch-up driver: draw every pixel of the current line whose time has come by
    /// `now`, from the state as it is now. Called before anything that changes video state,
    /// and at `HBlankStart` to finish the line. Does nothing when rendering per pixel (the
    /// `Pixel` events draw), or outside the visible lines.
    ///
    pub(super) fn catch_up(&mut self, now: u64) {
        if self.rendering != Rendering::CatchUp || self.vcount >= VBLANK_START_LINE {
            return;
        }
        let due = ((now - self.line_start) / CYCLES_PER_PIXEL as u64).min(WIDTH as u64) as usize;
        if due > self.pixels_drawn {
            self.draw(self.pixels_drawn, due);
            self.pixels_drawn = due;
        }
    }

    /// Draw pixels `from..to` of the current line from the state as it is now.
    fn draw(&mut self, from: usize, to: usize) {
        let backdrop: u16 = self.video.read(Region::Palette, BACKDROP);
        // No layer draws yet: no background candidates, and no sprite pixel.
        let no_sprite = Candidate { layer: Layer::Obj, priority: LOWEST_PRIORITY, color: None };
        let y = self.vcount as usize;
        for x in from..to {
            let (top, _) = top_two(&[], no_sprite, backdrop);
            self.frame.set_pixel(x, y, top.color);
        }
    }
}

#[cfg(test)]
mod tests;
