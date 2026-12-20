//! The frame sequencer: a 512 Hz step counter that clocks the PSG's length, sweep and envelope.
//! Values from GBATEK ("GBA Sound Channel 1/2", "GBA Sound Channel 4").
//!
//! 512 Hz against the 2^24 Hz master clock is one tick every 32768 cycles. Over an 8-step
//! cycle the length is clocked every other step (256 Hz: steps 0, 2, 4, 6), the sweep every
//! fourth (128 Hz: steps 2, 6) and the envelope once (64 Hz: step 7). Only the envelope has a
//! live caller so far; `Apu::on_event` will grow the length and sweep.
//!
//! The sequencer runs whether sound is enabled or not (the APU schedules it from power-on, like
//! the PPU's line clock); `Apu::on_event` consults the master enable before doing any work.
//!
//! *verify*: which step clocks each unit. GBATEK gives the rates, not the phase; this follows
//! the DMG's step order and clocks the current step, then advances.

/// Master-clock cycles per tick: 2^24 / 512.
pub const FRAME_CYCLES: u32 = 32768;

/// Steps in one cycle.
const STEPS: u8 = 8;
/// The step the envelope is clocked on (once per cycle, 64 Hz).
const ENVELOPE_STEP: u8 = 7;

/// What one tick clocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub length: bool,
    pub sweep: bool,
    pub envelope: bool,
}

/// The 8-step frame sequencer.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SoundFrameSequencer {
    /// The current step, 0–7.
    step: u8,
}

impl SoundFrameSequencer {
    /// One tick: report what the current step clocks, then advance.
    pub fn tick(&mut self) -> Tick {
        let step = self.step;
        self.step = (self.step + 1) % STEPS;
        Tick {
            length: step % 2 == 0,
            sweep: step == 2 || step == 6,
            envelope: step == ENVELOPE_STEP,
        }
    }
}

#[cfg(test)]
mod tests;
