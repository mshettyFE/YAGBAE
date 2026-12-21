//! The audio-output driver: the queue's consumer plus a resampler, producing samples at
//! the device's rate for a caller's buffer.
//!
//! short fill is an underrun: the caller decides whether the rest is silence or a held sample.

use super::{Consumer, Resampler, Sample};

/// How many queued samples to pull at a time when the resampler runs dry. 
const REFILL: usize = 256;

/// The consumer end of the audio queue, resampled to the device's rate on demand.
pub struct Output {
    consumer: Consumer,
    resampler: Resampler,
}

impl Output {
    /// Drive `consumer`, converting from `dac_rate` (the current `SOUNDBIAS` rate) to
    /// `device_rate`.
    pub fn new(consumer: Consumer, dac_rate: u32, device_rate: u32) -> Output {
        Output { consumer, resampler: Resampler::new(dac_rate, device_rate) }
    }

    /// `SOUNDBIAS` changed: the next `fill` uses the new rate. Rare (usually set at init).
    pub fn set_dac_rate(&mut self, dac_rate: u32) {
        self.resampler.set_dac_rate(dac_rate);
    }

    pub fn dac_rate(&self) -> u32 {
        self.resampler.dac_rate()
    }

    pub fn device_rate(&self) -> u32 {
        self.resampler.device_rate()
    }

    /// Samples still queued (not yet pulled into the resampler). For pacing.
    pub fn pending(&self) -> usize {
        self.consumer.len()
    }

    /// Fill `out` with the next resampled samples, oldest first, and return how many were
    /// produced. A count below `out.len()` is an underrun. Never blocks or allocates.
    pub fn fill(&mut self, out: &mut [Sample]) -> usize {
        let mut produced = 0;
        let mut input = [Sample::default(); REFILL];
        while produced < out.len() {
            while let Some(sample) = self.resampler.next() {
                out[produced] = sample;
                produced += 1;
                if produced == out.len() {
                    return produced;
                }
            }
            // The resampler needs more input and the queue is the source. Nothing queued means
            // an underrun: return what there is.
            let read = self.consumer.read_into(&mut input);
            if read == 0 {
                break;
            }
            for &sample in &input[..read] {
                self.resampler.push(sample);
            }
        }
        produced
    }
}

#[cfg(test)]
mod tests;
