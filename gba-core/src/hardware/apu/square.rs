//! A square channel's waveform: its 8-step duty pattern and current position. Channels 1 and 2
//! share it (channel 1 adds a sweep, owned elsewhere).
//!
//! The level is the raw duty bit. The envelope volume, the sweep, and how often `step` is called
//! (the frequency) are the engine's, not here. Values from GBATEK ("GBA Sound Channel 1/2").
//!
//! Playback starts at step 0, and a start/restart returns there (`restart`).
//!
//! *verify*: the phase of each pattern. GBATEK gives the duty fractions and their shapes; which
//! of the 8 steps are high, and that step 0 is first, is a choice.

/// The duty patterns: the level at each of the 8 steps of one period, giving 12.5%, 25%, 50%
/// and 75% duty.
const DUTY: [[bool; 8]; 4] = [
    [false, false, false, false, false, false, false, true],
    [true, false, false, false, false, false, false, true],
    [true, false, false, false, false, true, true, true],
    [false, true, true, true, true, true, true, false],
];

/// The 8-step pattern a channel's 2-bit duty field (`SOUNDxCNT_H`/`_L` bits 6–7) selects.
fn pattern(duty: u16) -> &'static [bool; 8] {
    &DUTY[duty as usize & 3]
}

/// A square channel's position in its duty pattern.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Square {
    /// The current step, 0–7.
    index: u8,
}

impl Square {
    /// Output the current duty step and move on: one frequency tick. `duty` is the channel's
    /// 2-bit duty field (`SOUNDxCNT_H`/`_L` bits 6–7).
    #[allow(dead_code)]
    pub fn step(&mut self, duty: u16) -> bool {
        let high = pattern(duty)[self.index as usize];
        self.index = (self.index + 1) & 7;
        high
    }

    /// The channel was (re)started: the phase returns to the first step.
    pub fn restart(&mut self) {
        self.index = 0;
    }
}

#[cfg(test)]
mod tests;
