//! The compositor's ordering: which layer is in front of which.
//!
//! So far only the backgrounds' order, sorted once per stretch of pixels 
//! (a sorted list, per stretch. Cheaper than prio queue at this size).
//! Placing the OBJ pixel into it, keeping
//! the top two, windows and blending come next.
//!

use crate::bitset::{BitSet, Member};
use crate::field::Field;

/// A layer the compositor chooses between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
const PRIORITY_BITS: Field<u16> = Field::new(0, 2);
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
/// aren't backgrounds (OBJ, the backdrop) are left out: OBJ is placed per pixel, the backdrop
/// is always last.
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

#[cfg(test)]
mod tests;
