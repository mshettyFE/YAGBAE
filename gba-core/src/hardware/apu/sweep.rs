//! Channel 1's frequency sweep. At 128 Hz (the frame sequencer's `sweep` step) it shifts the
//! frequency by `frequency >> shift`, up or down, and disables the channel when the result
//! reaches the top of the 11-bit frequency field. Values from GBATEK ("GBA Sound Channel 1 -
//! Tone & Sweep"): `X(t) = X(t-1) +/- X(t-1)/2^n`, sweep time in 7.8 ms units (0 = off), shift 0
//! = no change.
//!
//! *verify*: the edge cases. GBATEK gives the formula and that time 0 disables the sweep; a
//! trigger's immediate overflow check and the "zombie" write behaviour aren't modelled. Some
//! sources use `time != 0 || shift != 0` for enabled; this reads time 0 as off.

use crate::field::Field;

/// `SOUND1CNT_L`'s fields: the shift and time, and the direction.
const SHIFT: Field<u16> = Field::new(4, 3);
const DECREASING: Field<u16> = Field::bit(3);
const TIME: Field<u16> = Field::new(0, 3);

/// The frequency field's top in Hz: at or past it the sweep disables the channel.
const MAX_FREQUENCY: u16 = 2048;

/// What one sweep tick did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Nothing: the timer hasn't run out, the shift is 0, or the sweep is off.
    None,
    /// A new frequency.
    Frequency(u16),
    /// The frequency left the range: the channel is disabled.
    Disable,
}

/// Channel 1's sweep.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sweep {
    /// The shadow frequency, what each shift is measured against.
    frequency: u16,
    /// The time field: 128 Hz ticks between sweeps (0 = off).
    time: u8,
    /// The counter, reloaded from `time` after each sweep.
    counter: u8,
    /// The shift field: how far right to shift before adding or subtracting.
    shift: u8,
    /// 0 = increase, 1 = decrease.
    decreasing: bool,
}

impl Sweep {
    /// A trigger: take the frequency as the shadow, load the fields, and restart the timer.
    pub fn restart(&mut self, frequency: u16, control: u16) {
        self.frequency = frequency;
        self.time = TIME.get(control) as u8;
        self.shift = SHIFT.get(control) as u8;
        self.decreasing = DECREASING.flag(control);
        self.counter = self.time;
    }

    /// The frequency after one shift, or `None` if it reaches `MAX_FREQUENCY` or below zero.
    fn shifted(&self) -> Option<u16> {
        let delta = self.frequency >> self.shift;
        let next = if self.decreasing { self.frequency.checked_sub(delta)? } else { self.frequency.checked_add(delta)? };
        (next < MAX_FREQUENCY).then_some(next)
    }

    /// One 128 Hz tick: the frequency the sweep moves channel 1 to, or that it disables it.
    pub fn step(&mut self) -> Effect {
        if self.time == 0 || self.counter == 0 {
            return Effect::None;
        }
        self.counter -= 1;
        if self.counter > 0 {
            return Effect::None;
        }
        self.counter = self.time;
        if self.shift == 0 {
            return Effect::None;
        }
        match self.shifted() {
            Some(frequency) => {
                self.frequency = frequency;
                Effect::Frequency(frequency)
            }
            None => Effect::Disable,
        }
    }
}

#[cfg(test)]
mod tests;
