//! The compositor's ordering: which layer is in front of which.
//!
//! The backgrounds are sorted once per stretch of pixels (a sorted list; cheaper than a priority
//! queue at this size). OBJ is placed among them by priority, and the first two opaque pixels are
//! the ones that show (the second for blending). The renderer keeps those top two layer-major,
//! across a run (`render`); `top_two` here is the test-only reference it must agree with.
//!

use crate::bitset::{BitSet, Member};
use crate::field::Field;

/// A layer the compositor chooses between.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Layer {
    Bg0 = 0,
    Bg1 = 1,
    Bg2 = 2,
    Bg3 = 3,
    Obj = 4,
    Backdrop = 5,
}

impl Layer {
    /// Every layer, in bit order.
    pub const ALL: [Layer; 6] = [Layer::Bg0, Layer::Bg1, Layer::Bg2, Layer::Bg3, Layer::Obj, Layer::Backdrop];
    /// The backgrounds, by number: `BACKGROUNDS[n]` is BGn.
    pub const BACKGROUNDS: [Layer; BACKGROUND_COUNT] = [Layer::Bg0, Layer::Bg1, Layer::Bg2, Layer::Bg3];
}

impl Member for Layer {
    const ALL: &'static [Layer] = &Layer::ALL;
    fn position(self) -> u32 {
        self as u32
    }
}

/// A set of layers, in `BLDCNT`'s layout.
pub type Layers = BitSet<Layer>;

/// How many backgrounds there are, BG0–BG3.
pub const BACKGROUND_COUNT: usize = 4;

/// A priority's bits: `BGnCNT` bits 0–1 (and an OAM entry's attribute 2, bits 10–11).
pub const PRIORITY_BITS: Field<u16> = Field::new(0, 2);
/// The lowest priority, furthest back (0 is in front).
pub const LOWEST_PRIORITY: u8 = PRIORITY_BITS.mask() as u8;
const _: () = assert!(LOWEST_PRIORITY == 3);

/// The enabled backgrounds, front to back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackgroundOrder {
    /// The first `len` are the order; the rest are filler, never read.
    layers: [Layer; BACKGROUND_COUNT],
    /// How many of `layers` are the order: at most `BACKGROUND_COUNT`
    len: usize,
}

impl BackgroundOrder {
    /// The backgrounds, front first.
    pub fn as_slice(&self) -> &[Layer] {
        &self.layers[..self.len]
    }
}

/// Sort the backgrounds among `enabled` front to back: by priority (`priorities[n]` is BGn's,
/// 0 in front), and on a tie the lower background number in front. Members of `enabled` that
/// aren't backgrounds (OBJ, the backdrop) are left out: OBJ is offered between them by priority,
/// the backdrop is always last.
///
/// A background's priority is the same at every pixel of a stretch, which is why this runs
/// once per stretch rather than per pixel.
pub fn sort_backgrounds(enabled: Layers, priorities: [u8; BACKGROUND_COUNT]) -> BackgroundOrder {
    debug_assert!(priorities.iter().all(|&priority| priority <= LOWEST_PRIORITY), "priorities are 2 bits: {priorities:?}");
    let mut order = BackgroundOrder { layers: Layer::BACKGROUNDS, len: 0 };
    for layer in Layer::BACKGROUNDS.into_iter().filter(|&layer| enabled.contains(layer)) {
        order.layers[order.len] = layer;
        order.len += 1;
    }
    // The key is unique per background (the number breaks every tie), so an unstable sort
    // gives the one right order, without the allocation a stable sort may make.
    order.layers[..order.len].sort_unstable_by_key(|&layer| (priorities[layer as usize], layer as usize));
    order
}

/// One layer's pixel, before ordering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub layer: Layer,
    /// 0 (front) to `LOWEST_PRIORITY`: a background's from its `BGnCNT`, OBJ's from whichever
    /// sprite won this pixel in the sprite stage.
    pub priority: u8,
    /// The BGR555 colour, or `None` where the layer is transparent here.
    pub color: Option<u16>,
}

/// A pixel that made it through the ordering: opaque by construction.
/// The priority has done its job and isn't kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opaque {
    pub layer: Layer,
    pub color: u16,
}

/// The top two opaque pixels at one position, front first: the test-only reference for the
/// renderer's layer-major selection (`render`).
///
/// - `backgrounds`: this pixel's background candidates, in `sort_backgrounds`' order.
/// - `obj`: the OBJ pixel, placed in front of every background with the same or a worse
///   (higher) priority. `color: None` where no sprite drew.
/// - `backdrop`: the backdrop colour (palette entry 0), always last and always opaque.
///
/// There's always a top. The second is `None` only when the top is the backdrop: nothing is
/// under it. Blending needs the second, which is why the walk doesn't stop at the first.
#[cfg(test)]
pub fn top_two(backgrounds: &[Candidate], obj: Candidate, backdrop: u16) -> (Opaque, Option<Opaque>) {
    debug_assert_eq!(obj.layer, Layer::Obj);
    debug_assert!(
        backgrounds.windows(2).all(|pair| (pair[0].priority, pair[0].layer as u8) < (pair[1].priority, pair[1].layer as u8)),
        "backgrounds not in sorted order: {backgrounds:?}"
    );
    // OBJ goes before the first background that it ties with or beats.
    let place = backgrounds.iter().position(|background| obj.priority <= background.priority).unwrap_or(backgrounds.len());
    let (in_front, behind) = backgrounds.split_at(place);

    // Offer every candidate front to back; the first two opaque ones are kept.
    let mut kept = FirstTwo::default();
    for background in in_front {
        kept.offer(background.layer, background.color);
    }
    kept.offer(obj.layer, obj.color);
    for background in behind {
        kept.offer(background.layer, background.color);
    }
    kept.offer(Layer::Backdrop, Some(backdrop));
    (kept.first.expect("the backdrop is always opaque"), kept.second)
}

/// The first two opaque pixels offered, in the order they came.
#[cfg(test)]
#[derive(Default)]
struct FirstTwo {
    first: Option<Opaque>,
    second: Option<Opaque>,
}

#[cfg(test)]
impl FirstTwo {
    /// Keep `layer`'s pixel if it's opaque (`color` isn't `None`) and fewer than two are kept.
    fn offer(&mut self, layer: Layer, color: Option<u16>) {
        let Some(color) = color else { return };
        let pixel = Some(Opaque { layer, color });
        if self.first.is_none() {
            self.first = pixel;
        } else if self.second.is_none() {
            self.second = pixel;
        }
    }
}

#[cfg(test)]
mod tests;
