//! A channel's volume envelope: the volume starts at an initial value and steps up or down at a
//! programmable rate. Square channels 1/2 and noise channel 4 have one; the wave channel has a
//! static volume instead.
//!
//! From GBATEK ("GBA Sound Channel 1/2" / "GBA Sound Channel 4"): the control register's bits 8–10
//! step time (0 = no envelope), bit 11 direction (0 = decrease, 1 = increase), bits 12–15
//! initial volume.

use crate::field::Field;

/// The envelope fields, at the same bits in the square and noise control registers.
const STEP_TIME: Field<u16> = Field::new(8, 3);
const DIRECTION: Field<u16> = Field::bit(11);
const INITIAL_VOLUME: Field<u16> = Field::new(12, 4);

/// A volume envelope.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Envelope {
    /// The current volume, 0–15.
    volume: u8,
    /// 0 = decrease, 1 = increase.
    increasing: bool,
    /// Frame-sequencer ticks between volume steps.
    period: u8,
    /// Ticks left until the next step.
    count: u8,
    /// Running: a step time of 0 turns the envelope off.
    active: bool,
}

impl Envelope {
    /// A channel trigger: load the volume, direction and step time from its control register,
    /// and restart the counter.
    pub fn restart(&mut self, control: u16) {
        self.volume = INITIAL_VOLUME.get(control) as u8;
        self.increasing = DIRECTION.flag(control);
        self.period = STEP_TIME.get(control) as u8;
        self.count = self.period;
        self.active = self.period != 0;
    }

    /// One frame-sequencer tick (run at 64 Hz): step the volume when the counter runs out.
    #[allow(dead_code)]
    pub fn step(&mut self) {
        if !self.active {
            return;
        }
        self.count = self.count.saturating_sub(1);
        if self.count > 0 {
            return;
        }
        self.count = self.period;
        // Stops once it saturates 
        if self.increasing {
            if self.volume < 15 {
                self.volume += 1;
            } else {
                self.active = false;
            }
        } else if self.volume > 0 {
            self.volume -= 1;
        } else {
            self.active = false;
        }
    }

    /// The current volume, 0–15.
    #[allow(dead_code)]
    pub fn volume(&self) -> u8 {
        self.volume
    }
}

#[cfg(test)]
mod tests;
