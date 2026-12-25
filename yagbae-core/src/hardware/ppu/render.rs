use super::affine::AffineLine;
use super::affine_tiles::AffineBackground;
use super::compositor::{BACKGROUND_COUNT, Candidate, Layer, Layers, Opaque, PRIORITY_BITS, sort_backgrounds};
use super::effects::{Effect, Effects};
use super::frame::COLOR_BITS;
use super::frame::{CYCLES_PER_PIXEL, WIDTH};
use super::mosaic::Mosaic;
use super::registers::{
    AFFINE_BG2, AFFINE_BG3, BLDALPHA, BLDCNT, BLDY, DISPCNT, GREEN_SWAP, MOSAIC, WIN0H, WIN0V, WIN1H, WIN1V, WININ, WINOUT, bgcnt, hofs, vofs,
};
use super::text::{TILE_SIZE, TextBackground, TextRow};
use super::window::{WindowControl, Windows};
use super::{LINES_PER_FRAME, Ppu, Region, Rendering, VBLANK_START_LINE, bitmap};
use crate::field::Field;

/// Palette RAM offset of the backdrop colour: background palette entry 0.
const BACKDROP: u32 = 0;
/// Palette RAM offset of the OBJ palette: after the 256 background colours.
const OBJ_PALETTE: u32 = 256 * size_of::<u16>() as u32;

/// `DISPCNT` bits 0–2: the background mode, 0–5.
const BG_MODE: Field<u16> = Field::new(0, 3);
/// `DISPCNT` bits 8–12: BG0–BG3 and OBJ shown, in `Layer`'s bit order once shifted down.
const LAYER_ENABLES: Field<u16> = Field::new(8, 5);
/// `DISPCNT` bit 7, forced blank: "the video controller ... display[s] white lines".
const FORCED_BLANK: Field<u16> = Field::bit(7);
const WHITE: u16 = COLOR_BITS;
/// Green swap's bit 0: each pair of pixels (even x, odd x) has its green channels exchanged,
/// "applied to the final picture".
const SWAP_GREEN: Field<u16> = Field::bit(0);
const GREEN: Field<u16> = Field::new(5, 5);
/// `BGnCNT` bit 6: mosaic.
const BG_MOSAIC: Field<u16> = Field::bit(6);
/// `DISPCNT` bit 4: which of a bitmap mode's two frames is shown.
const FRAME_SELECT: Field<u16> = Field::bit(4);
/// Mode 0: four text backgrounds. Mode 1: BG0 and BG1 text, BG2 affine. Mode 2: BG2 and BG3
/// affine.
const MODE_0: u16 = 0;
const MODE_1: u16 = 1;
const MODE_2: u16 = 2;
/// BG2 and BG3's numbers, for their `BGnCNT`.
const BG2: usize = 2;
const BG3: usize = 3;
/// The bitmap modes, as BG2.
const MODE_3: u16 = 3;
const MODE_4: u16 = 4;
const MODE_5: u16 = 5;

impl Ppu {
    /// The per-pixel driver: the next pixel of the line has had its time, so draw it from the
    /// state as it is now (on a visible line), and move on.
    pub(super) fn draw_next_pixel(&mut self) {
        if !self.render_off && self.vcount < VBLANK_START_LINE {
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
        if self.render_off || self.rendering != Rendering::CatchUp || self.vcount >= VBLANK_START_LINE {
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
        let y = self.vcount as usize;
        if FORCED_BLANK.flag(dispcnt) {
            for x in from..to {
                self.frame.set_pixel(x, y, WHITE);
            }
            return;
        }
        let mode = BG_MODE.get(dispcnt);
        let mut shown = Layers::from_bits(LAYER_ENABLES.get(dispcnt));
        shown.remove_all(self.hidden);
        let enabled = shown.intersection(drawn_backgrounds(mode));
        let obj_shown = shown.contains(Layer::Obj);
        let priorities = std::array::from_fn(|number| PRIORITY_BITS.get(self.lcd.stored(bgcnt(number))) as u8);
        let order = sort_backgrounds(enabled, priorities);
        let backdrop: u16 = self.video.read(Region::Palette, BACKDROP);
        let mosaic = Mosaic::new(self.lcd.stored(MOSAIC));
        let lines_in = mosaic.backgrounds.lines_in(self.vcount as usize);
        let stretch = Stretch {
            mode,
            mosaic,
            bg_mosaic: std::array::from_fn(|number| BG_MOSAIC.flag(self.lcd.stored(bgcnt(number)))),
            bg2_mosaic: self.lcd.affine_line_back(AFFINE_BG2, lines_in),
            bg3_mosaic: self.lcd.affine_line_back(AFFINE_BG3, lines_in),
            second_frame: FRAME_SELECT.flag(dispcnt),
            bg2: self.lcd.affine_line(AFFINE_BG2),
            bg3: self.lcd.affine_line(AFFINE_BG3),
            affine: [BG2, BG3].map(|number| AffineBackground::new(self.lcd.stored(bgcnt(number)))),
            windows: Windows::new(
                dispcnt,
                [WIN0H, WIN1H, WIN0V, WIN1V].map(|register| self.lcd.stored(register)),
                self.lcd.stored(WININ),
                self.lcd.stored(WINOUT),
            ),
            text: std::array::from_fn(|number| {
                TextBackground::new(self.lcd.stored(bgcnt(number)), self.lcd.stored(hofs(number)), self.lcd.stored(vofs(number)))
            }),
        };
        let effects = Effects::new(self.lcd.stored(BLDCNT), self.lcd.stored(BLDALPHA), self.lcd.stored(BLDY));
        let green_swap = SWAP_GREEN.flag(self.lcd.stored(GREEN_SWAP));
        let order = order.as_slice();
        // Where the window control can change on this line: its rectangles' x edges.
        let edges = stretch.windows.x_edges(y);
        // A tile-row cache a text background (see `TextRow`). Stays valid for entire draw() call
        let mut text_row = [TextRow::default(); BACKGROUND_COUNT];
        // Per-pixel top-two state, filled layer by layer over a run (only `[x, end)` is used).
        let mut tops: [Option<Opaque>; WIDTH] = [None; WIDTH];
        let mut unders: [Option<Opaque>; WIDTH] = [None; WIDTH];
        let mut x = from;
        while x < to {
            let sprite = self.sprite_line.0[x];
            // The pixel's window: a layer it hides is absent here, as if transparent.
            let window = stretch.windows.at(x, y, obj_shown && sprite.window);
            // The OBJ window needs OBJ shown too.
            let obj = match sprite.entry {
                Some(entry) if obj_shown && window.layers.contains(Layer::Obj) => Some(Candidate {
                    layer: Layer::Obj,
                    priority: sprite.priority,
                    color: Some(self.video.read(Region::Palette, OBJ_PALETTE + entry as u32 * size_of::<u16>() as u32)),
                }),
                _ => None,
            };
            // The window, the OBJ pixel and the
            // layer order hold across a run of pixels, so they're worked out once per run
            // and only the backgrounds are sampled per pixel.
            let (merged, count) = merged_order(order, &priorities, obj);
            let layers = &merged[..count];
            // The run ends at the next pixel whose sprite differs, or the next window edge.
            let mut end = to;
            for next in (x + 1)..to {
                if self.sprite_line.0[next] != sprite {
                    end = next;
                    break;
                }
            }
            for &edge in edges.as_slice() {
                if edge > x {
                    end = end.min(edge);
                }
            }
            // Layer-major: sample each layer across the run, filling each pixel's top two. The
            // layers are in priority order, so the first opaque one is the top and the next the
            // pixel under it; a pixel is skipped once no further layer can change it.
            for px in x..end {
                tops[px] = None;
                unders[px] = None;
            }
            let semi_transparent = sprite.semi_transparent;
            for &layer in layers {
                if layer == Layer::Obj {
                    if let Some(obj) = obj {
                        let opaque = Opaque { layer: Layer::Obj, color: obj.color.expect("an OBJ candidate is opaque") };
                        for px in x..end {
                            if tops[px].is_none() {
                                tops[px] = Some(opaque);
                            } else if unders[px].is_none() {
                                unders[px] = Some(opaque);
                            }
                        }
                    }
                } else if window.layers.contains(layer) {
                    if let Some(background) = text_source(&stretch, layer) {
                        self.offer_text(
                            background,
                            layer,
                            x,
                            end,
                            y,
                            window,
                            semi_transparent,
                            &effects,
                            &mut tops,
                            &mut unders,
                            &mut text_row[layer as usize],
                        );
                    } else {
                        for px in x..end {
                            if let Some(top) = tops[px]
                                && (unders[px].is_some() || !needs_under(top, semi_transparent, window.effects, &effects))
                            {
                                continue;
                            }
                            if let Some(color) = self.background_pixel(&stretch, layer, px, y, &mut text_row) {
                                let opaque = Opaque { layer, color };
                                if tops[px].is_none() {
                                    tops[px] = Some(opaque);
                                } else if unders[px].is_none() {
                                    unders[px] = Some(opaque);
                                }
                            }
                        }
                    }
                }
            }
            for px in x..end {
                let top = tops[px].unwrap_or(Opaque { layer: Layer::Backdrop, color: backdrop });
                self.frame.set_pixel(px, y, effects.apply(top, unders[px], top.layer == Layer::Obj && semi_transparent, window.effects));
                // Green swap, once a pair's second (odd) pixel is drawn.
                if green_swap && px % 2 == 1 {
                    let (left, right) = (self.frame.pixel(px - 1, y), self.frame.pixel(px, y));
                    self.frame.set_pixel(px - 1, y, GREEN.put(GREEN.get(right)) | left & !GREEN.mask());
                    self.frame.set_pixel(px, y, GREEN.put(GREEN.get(left)) | right & !GREEN.mask());
                }
            }
            x = end;
        }
    }

    /// Background `layer`'s pixel at screen pixel `x` of this line, `y`, or `None` where it's
    /// transparent. Only for the layers `drawn_backgrounds` lets through.
    fn background_pixel(&self, stretch: &Stretch, layer: Layer, x: usize, y: usize, row: &mut [TextRow; BACKGROUND_COUNT]) -> Option<u16> {
        // With mosaic, the block's top-left pixel instead: for an affine line, its first
        // line's, sampled at the block's left column.
        let mosaic = stretch.bg_mosaic[layer as usize];
        let (x, y) = if mosaic { stretch.mosaic.backgrounds.origin(x, y) } else { (x, y) };
        let (bg2, bg3) = if mosaic { (&stretch.bg2_mosaic, &stretch.bg3_mosaic) } else { (&stretch.bg2, &stretch.bg3) };
        let bitmap = |bitmap| self.bitmap_pixel(bitmap, stretch.second_frame, bg2, x);
        match (stretch.mode, layer) {
            (MODE_0, Layer::Bg0 | Layer::Bg1 | Layer::Bg2 | Layer::Bg3) | (MODE_1, Layer::Bg0 | Layer::Bg1) => {
                self.text_pixel(&stretch.text[layer as usize], x, y, &mut row[layer as usize])
            }
            (MODE_1 | MODE_2, Layer::Bg2) => self.affine_tile_pixel(&stretch.affine[AFFINE_BG2], bg2, x),
            (MODE_2, Layer::Bg3) => self.affine_tile_pixel(&stretch.affine[AFFINE_BG3], bg3, x),
            (MODE_3, Layer::Bg2) => bitmap(bitmap::MODE_3),
            (MODE_4, Layer::Bg2) => bitmap(bitmap::MODE_4),
            (MODE_5, Layer::Bg2) => bitmap(bitmap::MODE_5),
            (mode, _) => unreachable!("{layer:?} isn't drawn in mode {mode}"),
        }
    }

    /// A text background's pass over the run `x..end`: fetch each tile row once and offer its up
    /// to `TILE_SIZE` pixels, instead of resolving the tile afresh per pixel (`text_pixel`). The
    /// caller guarantees `background` has no mosaic, so the background x is contiguous.
    #[allow(clippy::too_many_arguments)]
    fn offer_text(
        &self,
        background: &TextBackground,
        layer: Layer,
        x: usize,
        end: usize,
        y: usize,
        window: WindowControl,
        semi_transparent: bool,
        effects: &Effects,
        tops: &mut [Option<Opaque>; WIDTH],
        unders: &mut [Option<Opaque>; WIDTH],
        row: &mut TextRow,
    ) {
        let (width, height) = background.size();
        let bg_y = (y + background.scroll.1) & (height - 1);
        let mut bg_x = (x + background.scroll.0) & (width - 1);
        let mut px = x;
        while px < end {
            row.prepare(self, background, bg_x, bg_y);
            let in_tile = bg_x % TILE_SIZE;
            // To the tile's end, the run's end, or the map's edge (where `bg_x` wraps).
            let count = (TILE_SIZE - in_tile).min(end - px).min(width - bg_x);
            for k in 0..count {
                let at = px + k;
                if let Some(top) = tops[at]
                    && (unders[at].is_some() || !needs_under(top, semi_transparent, window.effects, effects))
                {
                    continue;
                }
                if let Some(color) = row.at(in_tile + k) {
                    let opaque = Opaque { layer, color };
                    if tops[at].is_none() {
                        tops[at] = Some(opaque);
                    } else if unders[at].is_none() {
                        unders[at] = Some(opaque);
                    }
                }
            }
            px += count;
            bg_x = (bg_x + count) & (width - 1);
        }
    }
}

/// The text background `layer` draws with for this stretch, or `None` when it isn't a text
/// background (an affine or bitmap layer, or a mode that doesn't draw it) or it uses mosaic
/// (drawn per pixel, since a block's origin isn't contiguous).
fn text_source(stretch: &Stretch, layer: Layer) -> Option<&TextBackground> {
    if stretch.bg_mosaic[layer as usize] {
        return None;
    }
    match (stretch.mode, layer) {
        (MODE_0, Layer::Bg0 | Layer::Bg1 | Layer::Bg2 | Layer::Bg3) | (MODE_1, Layer::Bg0 | Layer::Bg1) => Some(&stretch.text[layer as usize]),
        _ => None,
    }
}

/// The backgrounds in priority order with `obj` inserted before the first it ties with or beats.
/// Fixed across a run, so `draw` works it out once per run, not per pixel.
fn merged_order(order: &[Layer], priorities: &[u8; BACKGROUND_COUNT], obj: Option<Candidate>) -> ([Layer; BACKGROUND_COUNT + 1], usize) {
    let place = match obj {
        Some(obj) => order.partition_point(|&layer| priorities[layer as usize] < obj.priority),
        None => order.len(),
    };
    let mut merged = [Layer::Backdrop; BACKGROUND_COUNT + 1];
    let mut count = 0;
    for &layer in &order[..place] {
        merged[count] = layer;
        count += 1;
    }
    if obj.is_some() {
        merged[count] = Layer::Obj;
        count += 1;
    }
    for &layer in &order[place..] {
        merged[count] = layer;
        count += 1;
    }
    (merged, count)
}

/// Whether `Effects::apply` needs the pixel under `top`: alpha blending between a 1st and 2nd
/// target, or a semi-transparent sprite (which blends over a 2nd target whatever `BLDCNT` says).
fn needs_under(top: Opaque, sprite_semi_transparent: bool, effects_allowed: bool, effects: &Effects) -> bool {
    effects_allowed && ((top.layer == Layer::Obj && sprite_semi_transparent) || (effects.effect == Effect::Alpha && effects.first.contains(top.layer)))
}

/// Whether `dispcnt` selects a bitmap mode (3–5).
pub(super) fn bitmap_mode(dispcnt: u16) -> bool {
    (MODE_3..=MODE_5).contains(&BG_MODE.get(dispcnt))
}

impl Ppu {
    /// Whether background `bg` is a text background in the current mode: mode 0's BG0–BG3,
    /// mode 1's BG0–BG1. A background the mode doesn't have (mode 1's BG3, any of mode 2's,
    /// the bitmap modes') isn't.
    pub(super) fn is_text_background(&self, bg: usize) -> bool {
        matches!((BG_MODE.get(self.lcd.stored(DISPCNT)), bg), (MODE_0, 0..=3) | (MODE_1, 0..=1))
    }

    /// Draw `line`'s sprites into the sprite line buffer, if it's a visible line: from OAM,
    /// OBJ VRAM and `DISPCNT` as they are now, a line ahead of showing them.
    pub(super) fn sprite_line_for(&mut self, line: usize) {
        // Rendering off: only the compositor reads the sprite line, and it skips too, so don't
        // build the line at all (the frontend's `render_enabled(false)`).
        if self.render_off {
            return;
        }
        if line < VBLANK_START_LINE as usize {
            let dispcnt = self.lcd.stored(DISPCNT);
            self.draw_sprite_line(line, dispcnt, bitmap_mode(dispcnt));
        }
    }

    /// At HBlank start with `DISPCNT` bit 5: the next line's sprites.
    pub(super) fn draw_next_sprite_line(&mut self) {
        self.sprite_line_for((self.vcount as usize + 1) % LINES_PER_FRAME as usize);
    }
}

/// The register values the backgrounds are drawn from during one stretch (one `draw` call):
/// read once at its start, since anything that changes them ends the stretch first.
struct Stretch {
    /// `DISPCNT`'s background mode.
    mode: u16,
    /// The mosaic block sizes, and which backgrounds use theirs (`BGnCNT` bit 6).
    mosaic: Mosaic,
    bg_mosaic: [bool; BACKGROUND_COUNT],
    /// BG2's and BG3's affine lines at this mosaic block's first line.
    bg2_mosaic: AffineLine,
    bg3_mosaic: AffineLine,
    /// `DISPCNT`'s frame select: frame 1 of a two-frame bitmap mode.
    second_frame: bool,
    /// BG2's and BG3's affine lines: the affine tiled backgrounds draw through them, and the
    /// bitmap modes through BG2's.
    bg2: AffineLine,
    bg3: AffineLine,
    /// BG2 and BG3 as affine tiled backgrounds, in `AFFINE_BG2` / `AFFINE_BG3` order (decoded
    /// whatever the mode, like `text`).
    affine: [AffineBackground; 2],
    /// The windows: which layers each pixel may show.
    windows: Windows,
    /// BG0–BG3 as text backgrounds (decoded whatever the mode; only the text modes use them).
    text: [TextBackground; BACKGROUND_COUNT],
}

/// The backgrounds each mode draws: mode 0 BG0–BG3 (text), mode 1 BG0–BG1 (text) and BG2
/// (affine), mode 2 BG2–BG3 (affine), modes 3–5 BG2 (bitmap). A background a mode doesn't
/// have (mode 1's BG3, say) is never drawn; modes 6 and 7, "prohibited", draw none.
fn drawn_backgrounds(mode: u16) -> Layers {
    match mode {
        MODE_0 => [Layer::Bg0, Layer::Bg1, Layer::Bg2, Layer::Bg3].into_iter().collect(),
        MODE_1 => [Layer::Bg0, Layer::Bg1, Layer::Bg2].into_iter().collect(),
        MODE_2 => [Layer::Bg2, Layer::Bg3].into_iter().collect(),
        MODE_3 | MODE_4 | MODE_5 => [Layer::Bg2].into_iter().collect(),
        _ => Layers::default(),
    }
}

#[cfg(test)]
mod tests;
