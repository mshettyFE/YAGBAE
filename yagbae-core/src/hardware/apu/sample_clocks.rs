//! The APU's sample clocks: when each channel steps. A channel's waveform (`square.rs`,
//! `wave.rs`, `noise.rs`) knows nothing about timing; a divider counts master cycles and calls
//! its `step` when it runs out, then reloads. One divider per PSG channel; FIFOs A/B have none
//! (a timer clocks them).
//!
//! Master-clock cycles throughout, 2^24 Hz. A frequency write changes a divider's reload; the
//! count in flight keeps running, and the new reload takes effect on the next reset.

/// The 11-bit frequency field of `SOUND1CNT_X` / `SOUND2CNT_H` / `SOUND3CNT_X`.
const FREQUENCY: u16 = 0x07FF;

/// A sample clock: counts master cycles, fires a step when it runs out, and reloads.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divider {
    /// Master cycles between steps, from the frequency register.
    reload: u32,
    /// Master cycles left until the next step.
    count: u32,
}

impl Divider {
    fn new(reload: u32) -> Divider {
        let reload = reload.max(1);
        Divider { reload, count: reload }
    }

    /// A frequency write: the count in flight keeps running; the next reset takes `reload`.
    fn set_reload(&mut self, reload: u32) {
        self.reload = reload.max(1);
    }

    /// A channel start/restart: count down from the reload again.
    fn restart(&mut self) {
        self.count = self.reload;
    }

    /// One master cycle: whether the step fired and the divider reloaded.
    #[allow(dead_code)]
    pub fn tick(&mut self) -> bool {
        self.count = self.count.saturating_sub(1);
        if self.count == 0 {
            self.count = self.reload;
            true
        } else {
            false
        }
    }

    /// Advance `cycles` master cycles in one go: how many steps fired, with the count carried
    /// forward. Equivalent to `cycles` `tick`s (pinned by `advance_matches_ticking`)
    pub fn advance(&mut self, cycles: u64) -> u64 {
        let count = self.count as u64;
        if cycles < count {
            self.count -= cycles as u32;
            return 0;
        }
        let reload = self.reload as u64;
        let remaining = cycles - count;
        self.count = (reload - remaining % reload) as u32;
        1 + remaining / reload
    }

    /// Cycles between steps (the current reload), for tests and the future driver.
    #[allow(dead_code)]
    pub fn reload(&self) -> u32 {
        self.reload
    }
}

/// A square channel's step period in master cycles. Its frequency is `131072/(2048-n)` Hz, with
/// 8 duty steps per period, so `2^24 / (8 · 131072/(2048-n))` = `16 · (2048 - n)`.
pub fn square_reload(frequency: u16) -> u32 {
    16 * (2048 - (frequency & FREQUENCY) as u32)
}

/// The wave channel's step period. One 4-bit digit per `2097152/(2048-n)` Hz, so
/// `2^24 / (2^21/(2048-n))` = `8 · (2048 - n)`.
pub fn wave_reload(frequency: u16) -> u32 {
    8 * (2048 - (frequency & FREQUENCY) as u32)
}

/// The noise channel's step period. `524288 / r / 2^(s+1)` Hz shifts, with `r = 0` meaning 0.5:
/// `2^24 / (2^19/(r · 2^(s+1)))` = `r · 2^(s+6)`, or `2^(s+5)` when `r = 0`.
pub fn noise_reload(ratio: u16, shift: u16) -> u32 {
    let ratio = (ratio & 7) as u32;
    let shift = (shift & 0xF) as u32;
    if ratio == 0 {
        1 << (shift + 5)
    } else {
        ratio << (shift + 6)
    }
}

/// The APU's sample clocks, one `Divider` per PSG channel.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SampleClocks {
    /// Channels 1 and 2's duty-step clocks.
    square: [Divider; 2],
    /// Channel 3's digit clock.
    wave: Divider,
    /// Channel 4's shift clock.
    noise: Divider,
}

impl Default for SampleClocks {
    fn default() -> SampleClocks {
        SampleClocks {
            square: [Divider::new(square_reload(0)); 2],
            wave: Divider::new(wave_reload(0)),
            noise: Divider::new(noise_reload(0, 0)),
        }
    }
}

impl SampleClocks {
    /// A `SOUNDxCNT` write changed a channel's frequency: update its divider's reload.
    pub fn set_square(&mut self, channel: usize, frequency: u16) {
        self.square[channel].set_reload(square_reload(frequency));
    }

    pub fn set_wave(&mut self, frequency: u16) {
        self.wave.set_reload(wave_reload(frequency));
    }

    pub fn set_noise(&mut self, ratio: u16, shift: u16) {
        self.noise.set_reload(noise_reload(ratio, shift));
    }

    /// A channel start/restart: reset its divider.
    pub fn restart_square(&mut self, channel: usize) {
        self.square[channel].restart();
    }

    /// Advance every channel's clock by `cycles` master cycles: how many steps each fired
    /// (channels 1, 2, 3 and 4 in order). The DAC calls this once per sample.
    pub fn advance(&mut self, cycles: u64) -> [u64; 4] {
        [
            self.square[0].advance(cycles),
            self.square[1].advance(cycles),
            self.wave.advance(cycles),
            self.noise.advance(cycles),
        ]
    }

    pub fn restart_wave(&mut self) {
        self.wave.restart();
    }

    pub fn restart_noise(&mut self) {
        self.noise.restart();
    }

    /// A square channel's clock, for tests and the future driver.
    #[allow(dead_code)]
    pub fn square(&self, channel: usize) -> &Divider {
        &self.square[channel]
    }

    #[allow(dead_code)]
    pub fn wave(&self) -> &Divider {
        &self.wave
    }

    #[allow(dead_code)]
    pub fn noise(&self) -> &Divider {
        &self.noise
    }
}

#[cfg(test)]
mod tests;
