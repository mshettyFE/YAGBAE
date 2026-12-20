//! A channel's length counter: it counts down at 256 Hz (the frame sequencer's `length` step)
//! and, when the channel's length flag is set, stops the channel at zero. GBATEK: `SOUNDCNT_X`'s
//! channel status bits are "cleared when a sound ends (ie. when the length expires, as far as
//! length is enabled)".
//!
//! A trigger loads the counter from the length data, but only if the counter has run out
//! (*verify*: the DMG reloads only at 0; GBATEK doesn't spell out the GBA's). The data's max is
//! 64 (square/noise) or 256 (wave), and the counter runs `max - data`.

use crate::field::Field;

/// The length flag, bit 14 of a channel's control register: stop when the counter expires.
const FLAG: Field<u16> = Field::bit(14);

/// A channel's length counter.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Length {
    /// The counter, 1..=`max`; 0 means run out.
    counter: u16,
    /// The length flag: whether expiry stops the channel.
    enabled: bool,
}

impl Length {
    /// A trigger: read the length flag from `flag`, and reload `counter` from `data`'s low bits
    /// when it has run out. `max` is 64 (square/noise) or 256 (wave).
    pub fn load(&mut self, data: u16, flag: u16, max: u16) {
        self.enabled = FLAG.flag(flag);
        if self.counter == 0 {
            self.counter = max - (data & (max - 1));
        }
    }

    /// One 256 Hz tick: whether the channel's length just expired.
    pub fn step(&mut self) -> bool {
        if !self.enabled || self.counter == 0 {
            return false;
        }
        self.counter -= 1;
        self.counter == 0
    }

    /// The counter, for tests.
    #[allow(dead_code)]
    pub fn counter(&self) -> u16 {
        self.counter
    }
}

#[cfg(test)]
mod tests;
