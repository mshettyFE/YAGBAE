//! The host-output transport: a bounded single-producer/single-consumer queue of DAC samples
//! (`Sample`), and the sample type itself.
//!
//! The APU mixes one `Sample` per DAC tick (`SOUNDBIAS`'s rate, `apu.rs`); the host drains them
//! to feed the audio device. Producer and consumer run on different threads — the emulator and
//! the audio callback — so the queue is:
//!
//! - **lock-free SPSC**: one thread pushes, one reads, no lock and no allocation on either path
//!   (an audio callback must not block or allocate);
//! - **bounded**: a fixed power-of-two capacity, so latency is bounded and the full case has a
//!   policy rather than growth. A full queue drops the *newest* sample and counts it
//!   (`Producer::dropped`); an empty one returns a short (possibly zero) read, and the consumer
//!   decides what silence means;
//! - **safe**: the slots are `AtomicU32`s, not `UnsafeCell` (the core has no `unsafe`). A
//!   sample is two `u16`s packed into one `u32`, so each slot is a single atomic.
//!
//! The queue is agnostic to the *rate* of what it carries: it is a plain FIFO.
//!

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

mod output;
mod resampler;

pub use output::Output;
pub use resampler::Resampler;

/// One mixed stereo sample: an unsigned 10-bit DAC code per side, `0..=0x3FF`, the bias at
/// silence (`mixer::Control::mix`).
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub left: u16,
    pub right: u16,
}

impl Sample {
    /// The two codes packed into one `u32` for the queue's atomic slots: left low, right high.
    fn pack(self) -> u32 {
        self.left as u32 | (self.right as u32) << 16
    }

    fn unpack(bits: u32) -> Sample {
        Sample { left: bits as u16, right: (bits >> 16) as u16 }
    }

    /// The left and right codes as signed 16-bit samples, silence at 0: the 10-bit code less
    /// `bias` (the DAC's, from `SOUNDBIAS`), widened 6 bits.
    pub fn to_i16(self, bias: u16) -> [i16; 2] {
        [widen(self.left, bias), widen(self.right, bias)]
    }

    /// The left and right codes as normalized floats in `[-1, 1]`, silence at 0.
    pub fn to_f32(self, bias: u16) -> [f32; 2] {
        [normalize(self.left, bias), normalize(self.right, bias)]
    }
}

/// One code less `bias`, widened 6 bits (10-bit → 16-bit) and clipped: a non-default bias makes
/// the range lopsided, so the far end can exceed full scale.
fn widen(code: u16, bias: u16) -> i16 {
    ((code as i32 - bias as i32) * 64).clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

/// One code less `bias`, normalized: `0x200` apart from it is full scale.
fn normalize(code: u16, bias: u16) -> f32 {
    ((code as f32 - bias as f32) / 0x200 as f32).clamp(-1.0, 1.0)
}

/// One source of the APU's mix, for a **stem**: a debug render of a single source instead of the
/// full mix (`Apu::set_solo`), so the headless `wav` can isolate a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// PSG channel 1-4 (0-3).
    Psg(usize),
    /// Direct Sound FIFO A (0) or B (1).
    Fifo(usize),
}

/// The state a `Producer` and `Consumer` share. `written` and `read` are monotonically
/// increasing counts (never wrapped), so `written - read` is the length and `count & mask`
/// indexes the slot; the difference also distinguishes full from empty without a spare slot.
///

/// The length is always far below half the range, so a wrapping difference is the true length;
struct Inner {
    slots: Box<[AtomicU32]>,
    mask: usize,
    written: AtomicUsize,
    read: AtomicUsize,
    /// Samples `push` refused because the queue was full (diagnostic; a full queue is a host
    /// that fell behind, not a bug).
    dropped: AtomicUsize,
}

/// The queue, before it is split. Hold it only long enough to call `split`; the two halves are
/// what the threads use.
pub struct Queue {
    inner: Arc<Inner>,
}

/// The producer half: the emulator pushes samples here. One thread only.
///
#[derive(Clone)]
pub struct Producer {
    inner: Arc<Inner>,
}

/// The consumer half: the audio callback reads samples here. One thread only.
pub struct Consumer {
    inner: Arc<Inner>,
}

impl Queue {
    /// A queue holding up to `capacity` samples (rounded up to a power of two, at least 1).
    pub fn new(capacity: usize) -> Queue {
        let size = capacity.max(1).next_power_of_two();
        let slots = (0..size).map(|_| AtomicU32::new(0)).collect::<Vec<_>>().into_boxed_slice();
        Queue { inner: Arc::new(Inner { slots, mask: size - 1, written: AtomicUsize::new(0), read: AtomicUsize::new(0), dropped: AtomicUsize::new(0) }) }
    }

    /// The producer and consumer halves. Each is `Send`, so the pair can cross to the two
    /// threads that use it.
    pub fn split(self) -> (Producer, Consumer) {
        let consumer = Consumer { inner: self.inner.clone() };
        (Producer { inner: self.inner }, consumer)
    }
}

impl Producer {
    /// Queue `sample`, returning whether it fit. When the queue is full the sample is dropped
    /// and counted (`dropped`), keeping the latency bounded rather than growing or blocking.
    pub fn push(&self, sample: Sample) -> bool {
        let written = self.inner.written.load(Ordering::Relaxed);
        let read = self.inner.read.load(Ordering::Acquire);
        if written.wrapping_sub(read) >= self.inner.slots.len() {
            self.inner.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        self.inner.slots[written & self.inner.mask].store(sample.pack(), Ordering::Relaxed);
        // Release: the slot store above must be visible before the writer publishes the count.
        self.inner.written.store(written.wrapping_add(1), Ordering::Release);
        true
    }

    /// Samples queued but not yet read.
    pub fn len(&self) -> usize {
        self.inner.written.load(Ordering::Relaxed).wrapping_sub(self.inner.read.load(Ordering::Acquire))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The capacity a full queue refuses beyond.
    pub fn capacity(&self) -> usize {
        self.inner.slots.len()
    }

    /// How many samples `push` has dropped because the queue was full.
    pub fn dropped(&self) -> usize {
        self.inner.dropped.load(Ordering::Relaxed)
    }
}

impl Consumer {
    /// Copy up to `out.len()` oldest samples into `out`, oldest first; return how many were
    /// copied. Zero is an underrun: the caller decides whether that is silence or a held sample.
    pub fn read_into(&self, out: &mut [Sample]) -> usize {
        let read = self.inner.read.load(Ordering::Relaxed);
        let written = self.inner.written.load(Ordering::Acquire);
        // `written` is read once; a concurrent push either lands before it (counted here) or
        // after (left for the next read), never half.
        let n = written.wrapping_sub(read).min(out.len());
        for (i, slot) in out[..n].iter_mut().enumerate() {
            *slot = Sample::unpack(self.inner.slots[read.wrapping_add(i) & self.inner.mask].load(Ordering::Relaxed));
        }
        if n > 0 {
            // Release: the slot loads above must complete before the reader publishes the count.
            self.inner.read.store(read.wrapping_add(n), Ordering::Release);
        }
        n
    }

    /// Samples queued but not yet read.
    pub fn len(&self) -> usize {
        self.inner.written.load(Ordering::Acquire).wrapping_sub(self.inner.read.load(Ordering::Relaxed))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn capacity(&self) -> usize {
        self.inner.slots.len()
    }
}

#[cfg(test)]
mod tests;
