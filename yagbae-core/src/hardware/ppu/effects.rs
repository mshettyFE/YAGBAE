//! Colour effects: alpha blending, brightening, darkening, applied to a pixel's top two opaque
//! layers after windows and priority. Values from GBATEK ("LCD I/O Color Special Effects").
//! See `design/ppu.md`, "Colour effects".
//!
//! Pure, on plain values: which layers are targets, which effect, how strong, and the
//! per-channel arithmetic.

use super::compositor::{Layers, Opaque};
use super::frame::COLOR_BITS;
use crate::field::Field;

/// `BLDCNT`: the 1st targets (bits 0–5: BG0–BG3, OBJ, backdrop, `Layer`'s bit order), the
/// effect (6–7), the 2nd targets (8–13).
const FIRST_TARGETS: Field<u16> = Field::new(0, 6);
const EFFECT: Field<u16> = Field::new(6, 2);
const SECOND_TARGETS: Field<u16> = Field::new(8, 6);
/// `BLDALPHA`: EVA (bits 0–4), EVB (8–12). `BLDY`: EVY (0–4).
const EVA: Field<u16> = Field::new(0, 5);
const EVB: Field<u16> = Field::new(8, 5);
const EVY: Field<u16> = Field::new(0, 5);
/// A coefficient is sixteenths: "0..16 = 0/16..16/16, 17..31=16/16".
const FULL: u16 = 16;
const SIXTEENTHS: u32 = 4;
/// A BGR555 colour's three 5-bit channels.
const CHANNEL_BITS: u32 = 5;
const CHANNELS: [Field<u16>; 3] = [Field::new(0, CHANNEL_BITS), Field::new(CHANNEL_BITS, CHANNEL_BITS), Field::new(2 * CHANNEL_BITS, CHANNEL_BITS)];
const CHANNEL_MAX: u16 = (1 << CHANNEL_BITS) - 1;

/// The effect `BLDCNT` selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    /// "1st+2nd Target mixed".
    Alpha,
    /// "1st Target becomes whiter".
    Brighten,
    /// "1st Target becomes blacker".
    Darken,
}

/// The effect registers, decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effects {
    pub effect: Effect,
    pub first: Layers,
    pub second: Layers,
    /// The coefficients, in sixteenths, 17 and up clamped to 16.
    pub eva: u16,
    pub evb: u16,
    pub evy: u16,
}

impl Effects {
    pub fn new(bldcnt: u16, bldalpha: u16, bldy: u16) -> Effects {
        let coefficient = |field: Field<u16>, register| field.get(register).min(FULL);
        Effects {
            effect: [Effect::None, Effect::Alpha, Effect::Brighten, Effect::Darken][EFFECT.get(bldcnt) as usize],
            first: Layers::from_bits(FIRST_TARGETS.get(bldcnt)),
            second: Layers::from_bits(SECOND_TARGETS.get(bldcnt)),
            eva: coefficient(EVA, bldalpha),
            evb: coefficient(EVB, bldalpha),
            evy: coefficient(EVY, bldy),
        }
    }

    /// The colour a pixel shows, from its top two opaque layers.
    ///
    /// - `effects_allowed`: the pixel's window allows colour effects (no windows: always).
    ///   *Verify*: whether a semi-transparent sprite still blends where its window disables
    ///   effects; here it doesn't.
    /// - `semi_transparent`: the top is a semi-transparent sprite's pixel. Over a 2nd target
    ///   it always alpha-blends, "regardless of BLDCNT Bit 4" and "Bit 6-7", and then
    ///   "semi-transparency becomes priority, and the brightness effect will not take place".
    /// - Alpha blending needs the top to be a 1st target and the pixel right under it a 2nd
    ///   ("if so - and only if so"); brightness only the top a 1st target.
    pub fn apply(&self, top: Opaque, under: Option<Opaque>, semi_transparent: bool, effects_allowed: bool) -> u16 {
        if !effects_allowed {
            return top.color;
        }
        let under_is_second = under.filter(|under| self.second.contains(under.layer));
        if let Some(under) = under_is_second.filter(|_| semi_transparent) {
            return blend(top.color, under.color, self.eva, self.evb);
        }
        if !self.first.contains(top.layer) {
            return top.color;
        }
        match self.effect {
            Effect::None => top.color,
            Effect::Alpha => under_is_second.map_or(top.color, |under| blend(top.color, under.color, self.eva, self.evb)),
            Effect::Brighten => per_channel(top.color, |c| c + (((CHANNEL_MAX - c) * self.evy) >> SIXTEENTHS)),
            Effect::Darken => per_channel(top.color, |c| c - ((c * self.evy) >> SIXTEENTHS)),
        }
    }
}

/// Alpha blending, per channel: "I = MIN ( 31, I1st*EVA + I2nd*EVB )", the coefficients in
/// sixteenths (rounded down: *verify*).
pub fn blend(first: u16, second: u16, eva: u16, evb: u16) -> u16 {
    let mut color = 0;
    for channel in CHANNELS {
        let mixed = (channel.get(first) * eva + channel.get(second) * evb) >> SIXTEENTHS;
        channel.set(&mut color, mixed.min(CHANNEL_MAX));
    }
    color
}

/// `change` applied to each 5-bit channel of `color` (bit 15 dropped).
fn per_channel(color: u16, change: impl Fn(u16) -> u16) -> u16 {
    let mut result = 0;
    for channel in CHANNELS {
        channel.set(&mut result, change(channel.get(color)));
    }
    result & COLOR_BITS
}

#[cfg(test)]
mod tests;
