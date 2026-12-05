use super::affine::AffineLine;
use super::compositor::{BACKGROUND_COUNT, Candidate, LOWEST_PRIORITY, Layer, Layers, PRIORITY_BITS, sort_backgrounds, top_two};
use super::frame::{CYCLES_PER_PIXEL, WIDTH};
use super::registers::{AFFINE_BG2, DISPCNT, bgcnt};
use super::{Ppu, Region, Rendering, VBLANK_START_LINE};
use crate::field::Field;

/// Palette RAM offset of the backdrop colour: background palette entry 0.
const BACKDROP: u32 = 0;

/// `DISPCNT` bits 0–2: the background mode, 0–5.
const BG_MODE: Field<u16> = Field::new(0, 3);
/// `DISPCNT` bits 8–12: BG0–BG3 and OBJ shown, in `Layer`'s bit order once shifted down.
const LAYER_ENABLES: Field<u16> = Field::new(8, 5);
/// Mode 3: one 240 × 160 direct-colour bitmap, as BG2.
const MODE_3: u16 = 3;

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

    /// Draw pixels `from..to` of the current line from the state as it is now. The registers
    /// are read once for the stretch: whatever changes them catches up first, so they hold
    /// across it.
    fn draw(&mut self, from: usize, to: usize) {
        let dispcnt = self.lcd.stored(DISPCNT);
        let mode = BG_MODE.get(dispcnt);
        let enabled = Layers::from_bits(LAYER_ENABLES.get(dispcnt)).intersection(drawn_backgrounds(mode));
        let priorities = std::array::from_fn(|number| PRIORITY_BITS.get(self.lcd.stored(bgcnt(number))) as u8);
        let order = sort_backgrounds(enabled, priorities);
        let backdrop: u16 = self.video.read(Region::Palette, BACKDROP);
        // BG2's affine line: the bitmap modes draw through it.
        let bg2 = self.lcd.affine_line(AFFINE_BG2);
        // No sprites yet.
        let no_sprite = Candidate { layer: Layer::Obj, priority: LOWEST_PRIORITY, color: None };
        let y = self.vcount as usize;
        let mut candidates = [no_sprite; BACKGROUND_COUNT];
        let candidates = &mut candidates[..order.as_slice().len()];
        for x in from..to {
            for (candidate, &layer) in candidates.iter_mut().zip(order.as_slice()) {
                *candidate = Candidate { layer, priority: priorities[layer as usize], color: self.background_pixel(mode, layer, &bg2, x) };
            }
            let (top, _) = top_two(candidates, no_sprite, backdrop);
            self.frame.set_pixel(x, y, top.color);
        }
    }

    /// Background `layer`'s pixel at screen pixel `x` of this line in `mode`, or `None` where
    /// it's transparent. 
    fn background_pixel(&self, mode: u16, layer: Layer, bg2: &AffineLine, x: usize) -> Option<u16> {
        match (mode, layer) {
            (MODE_3, Layer::Bg2) => self.mode3_pixel(bg2, x),
            _ => unreachable!("{layer:?} isn't drawn in mode {mode}"),
        }
    }
}

/// The backgrounds drawn in `mode`, so far: mode 3's BG2. The rest of each mode's backgrounds
/// (mode 0: BG0–BG3, 1: BG0–BG2, 2: BG2–BG3, 4–5: BG2) come with their layers; until then
/// they're left out, as if not enabled.
fn drawn_backgrounds(mode: u16) -> Layers {
    match mode {
        MODE_3 => [Layer::Bg2].into_iter().collect(),
        _ => Layers::default(),
    }
}

#[cfg(test)]
mod tests;
