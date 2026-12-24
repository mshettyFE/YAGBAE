//! The audio queue: FIFO order, wraparound, the full/empty policies, that it crosses threads,
//! and that it matches a `VecDeque` reference over a randomized trace.

use std::collections::VecDeque;

use super::*;
use crate::test_rng::{RngExt, seeded};

fn sample(left: u16, right: u16) -> Sample {
    Sample { left, right }
}

/// The obviously-correct oracle: a `VecDeque` with the same capacity and the same full policy
/// (drop the newest). The queue must agree with it on every observable step.
struct Reference {
    entries: VecDeque<Sample>,
    capacity: usize,
    dropped: usize,
}

impl Reference {
    fn new(capacity: usize) -> Reference {
        Reference { entries: VecDeque::new(), capacity, dropped: 0 }
    }

    fn push(&mut self, sample: Sample) -> bool {
        if self.entries.len() >= self.capacity {
            self.dropped += 1;
            return false;
        }
        self.entries.push_back(sample);
        true
    }

    fn read_into(&mut self, out: &mut [Sample]) -> usize {
        let mut n = 0;
        while n < out.len() {
            match self.entries.pop_front() {
                Some(sample) => {
                    out[n] = sample;
                    n += 1;
                }
                None => break,
            }
        }
        n
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Samples come out in the order they went in, across a wrap of the indexing.
#[test]
fn fifo_order_across_a_wrap() {
    let (producer, consumer) = Queue::new(4).split();
    assert!(producer.push(sample(1, 10)));
    assert!(producer.push(sample(2, 20)));
    assert!(producer.push(sample(3, 30)));
    let mut out = [Sample::default(); 1];
    assert_eq!(consumer.read_into(&mut out), 1);
    assert_eq!(out[0], sample(1, 10), "oldest first");
    // The next two wrap the queue back to slot 0 and 1.
    assert!(producer.push(sample(4, 40)));
    assert!(producer.push(sample(5, 50)));
    let mut out = [Sample::default(); 4];
    assert_eq!(consumer.read_into(&mut out), 4);
    assert_eq!(out, [sample(2, 20), sample(3, 30), sample(4, 40), sample(5, 50)], "the wrapped slots kept their order");
    assert_eq!(consumer.read_into(&mut out), 0);
}

/// A full queue drops the newest sample and counts it; it doesn't overwrite queued ones.
#[test]
fn full_drops_the_newest() {
    let (producer, consumer) = Queue::new(2).split();
    assert_eq!(producer.capacity(), 2);
    assert!(producer.push(sample(1, 1)));
    assert!(producer.push(sample(2, 2)));
    assert!(!producer.push(sample(3, 3)), "the third doesn't fit");
    assert_eq!(producer.len(), 2);
    assert_eq!(producer.dropped(), 1);
    // The two that fit are intact and in order, and the dropped sample is gone, not queued.
    let mut out = [Sample::default(); 4];
    assert_eq!(consumer.read_into(&mut out), 2);
    assert_eq!(out[..2], [sample(1, 1), sample(2, 2)]);
    assert!(producer.push(sample(4, 4)));
    assert_eq!(consumer.read_into(&mut out), 1);
    assert_eq!(out[0], sample(4, 4));
}

/// An empty queue reads zero, and a zero-length read is a no-op that doesn't consume.
#[test]
fn empty_reads_zero() {
    let (producer, consumer) = Queue::new(8).split();
    let mut out = [Sample::default(); 4];
    assert!(consumer.is_empty());
    assert_eq!(consumer.read_into(&mut out), 0);
    assert_eq!(consumer.read_into(&mut []), 0);
    producer.push(sample(7, 7));
    assert_eq!(consumer.read_into(&mut []), 0, "a zero-length read consumes nothing");
    assert_eq!(producer.len(), 1);
    assert_eq!(consumer.read_into(&mut out), 1);
    assert_eq!(out[0], sample(7, 7));
}

/// The capacity is rounded up to a power of two, so the index can be a mask.
#[test]
fn capacity_is_power_of_two() {
    assert_eq!(Queue::new(1).split().0.capacity(), 1);
    assert_eq!(Queue::new(3).split().0.capacity(), 4);
    assert_eq!(Queue::new(5).split().0.capacity(), 8);
    assert_eq!(Queue::new(0).split().0.capacity(), 1, "at least one slot");
}

/// Both halves report the same length from their own side.
#[test]
fn length_is_shared() {
    let (producer, consumer) = Queue::new(4).split();
    assert_eq!(producer.len(), consumer.len());
    producer.push(sample(1, 1));
    producer.push(sample(2, 2));
    assert_eq!(producer.len(), 2);
    assert_eq!(consumer.len(), 2);
    consumer.read_into(&mut [Sample::default(); 1]);
    assert_eq!(producer.len(), 1);
    assert_eq!(consumer.len(), 1);
}

/// The differential test: the same randomized op trace into the queue and the `VecDeque`
/// reference, agreeing on every observable result at every step.
#[test]
fn matches_the_vecdeque_reference() {
    let mut rng = seeded(0x0A0D_1000);
    let (producer, consumer) = Queue::new(16).split();
    let mut reference = Reference::new(producer.capacity());
    let mut out = [Sample::default(); 9];
    let mut expected = [Sample::default(); 9];

    for step in 0..20_000 {
        match rng.random_range(0..3) {
            // Two pushes to every read, so the full and partial-read cases are both hit often.
            0 | 1 => {
                let sample = sample(rng.random(), rng.random());
                assert_eq!(producer.push(sample), reference.push(sample), "push at step {step}");
            }
            _ => {
                let n = rng.random_range(0..=out.len());
                let got = consumer.read_into(&mut out[..n]);
                let want = reference.read_into(&mut expected[..n]);
                assert_eq!(got, want, "read count at step {step}");
                assert_eq!(out[..got], expected[..want], "read contents at step {step}");
            }
        }
        assert_eq!(producer.len(), reference.len(), "producer len at step {step}");
        assert_eq!(consumer.len(), reference.len(), "consumer len at step {step}");
        assert_eq!(producer.is_empty(), reference.len() == 0, "empty at step {step}");
        assert_eq!(producer.dropped(), reference.dropped, "dropped at step {step}");
    }
    assert!(reference.dropped > 0, "the trace exercised the full case");
}

/// The point of the whole type: the producer and consumer are on different threads, in order,
/// with no lock.
#[test]
fn crosses_threads_in_order() {
    use std::thread;

    const COUNT: u32 = 50_000;
    let (producer, consumer) = Queue::new(256).split();

    // A spin rather than a blocking wait: the consumer may run ahead of the producer, which is
    // the underrun case in miniature.
    let writer = thread::spawn(move || {
        for i in 0..COUNT {
            let sample = sample(i as u16, !(i as u16));
            while !producer.push(sample) {
                std::hint::spin_loop();
            }
        }
    });

    let mut next = 0;
    let mut out = [Sample::default(); 37];
    while next < COUNT {
        let n = consumer.read_into(&mut out);
        if n == 0 {
            std::hint::spin_loop();
            continue;
        }
        for &got in &out[..n] {
            assert_eq!(got, sample(next as u16, !(next as u16)), "sample {next}");
            next += 1;
        }
    }
    writer.join().unwrap();
    assert_eq!(consumer.read_into(&mut out), 0);
}

/// The cursor arithmetic wraps rather than panicking. The counts are seeded near the top of the
/// range so a few pushes and reads cross the wrap; with plain `-`/`+` this panics in a debug
/// build.
#[test]
fn cursors_wrap_without_panicking() {
    use std::sync::atomic::Ordering;

    let queue = Queue::new(4);
    let inner = queue.inner.clone();
    // Two samples queued: `written` is two ahead of `read`.
    inner.written.store(usize::MAX - 1, Ordering::Relaxed);
    inner.read.store(usize::MAX - 3, Ordering::Relaxed);
    let (producer, consumer) = queue.split();
    assert_eq!(producer.len(), 2);
    assert_eq!(consumer.len(), 2);

    // Reading those two doesn't cross anything (their slots were never filled, so they're
    // default), and brings `read` up to `usize::MAX - 1`.
    let mut out = [Sample::default(); 4];
    assert_eq!(consumer.read_into(&mut out), 2);
    assert_eq!(consumer.len(), 0);

    // Push past the top: `written` wraps from `usize::MAX` to 0.
    assert!(producer.push(sample(3, 3)));
    assert!(producer.push(sample(4, 4)));
    assert_eq!(producer.len(), 2, "length across the wrap");
    assert_eq!(consumer.read_into(&mut out), 2);
    assert_eq!(out[..2], [sample(3, 3), sample(4, 4)]);

    // And `read` wraps too, from `usize::MAX - 1` through `usize::MAX` to 0.
    assert!(producer.push(sample(5, 5)));
    assert!(producer.push(sample(6, 6)));
    assert_eq!(consumer.read_into(&mut out), 2);
    assert_eq!(out[..2], [sample(5, 5), sample(6, 6)]);
}

/// Both halves are `Send` (the split is the whole point); a compile-time check.
#[test]
fn halves_are_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Producer>();
    assert_send::<Consumer>();
}

/// The core feeds the queue end to end: a program that turns sound on makes the DAC emit samples
/// into the consumer (`Gba::enable_audio`). No channel is playing, so every sample is the DAC's
/// bias — enough to prove the wiring from the sound registers through the sample event.
#[test]
fn the_core_feeds_the_queue() {
    // mov r0, #0x04000000 ; mov r1, #0x80 ; strh r1, [r0, #0x84] ; b .
    //                                     ^ SOUNDCNT_X, master enable (bit 7)
    let mut rom = Vec::new();
    for word in [0xE3A0_0404u32, 0xE3A0_1080, 0xE1C0_18B4, 0xEAFF_FFFE] {
        rom.extend_from_slice(&word.to_le_bytes());
    }
    let mut gba = crate::Gba::new(rom);
    let consumer = gba.enable_audio(4096);
    gba.run_frame();
    let mut out = vec![Sample::default(); 64];
    let read = consumer.read_into(&mut out);
    assert!(read > 0, "the DAC produced samples into the queue");
    const BIAS: u16 = 0x200;
    assert!(out[..read].iter().all(|&s| s.left == BIAS && s.right == BIAS), "silence is the bias: {:?}", &out[..read]);
}

/// The host conversion subtracts the DAC's bias: the bias code maps to 0, and the far end clips
/// when the bias isn't the midpoint.
#[test]
fn the_host_conversion_takes_the_bias() {
    assert_eq!(sample(0x200, 0x200).to_i16(0x200), [0, 0], "silence at the default bias");
    assert_eq!(sample(0x200, 0x200).to_f32(0x200), [0.0, 0.0]);
    assert_eq!(sample(0x000, 0x3FF).to_i16(0x200), [-32768, 32704], "full scale either side");
    // A non-default bias moves where silence sits.
    assert_eq!(sample(0x100, 0x100).to_i16(0x100), [0, 0]);
    assert_eq!(sample(0x100, 0x100).to_f32(0x100), [0.0, 0.0]);
    // ...and the far end clips rather than wrapping.
    assert_eq!(sample(0x3FF, 0x3FF).to_i16(0x000), [i16::MAX, i16::MAX]);
    assert_eq!(sample(0x3FF, 0x3FF).to_f32(0x000), [1.0, 1.0]);
}

/// The whole core path for a known tone: program square channel 1 at ~440 Hz, capture the mix
/// through the queue and resampler, and check (Goertzel) the energy is at 440, not elsewhere.
#[test]
fn a_tone_lands_at_its_frequency() {
    let mut gba = crate::Gba::new(0xEAFF_FFFEu32.to_le_bytes().to_vec()); // b . (idle)
    let consumer = gba.enable_audio(65_536);
    gba.poke16(0x0400_0084, 0x0080); // SOUNDCNT_X: master enable
    gba.poke16(0x0400_0080, 0xFF77); // SOUNDCNT_L: master volume 7 both sides, all enabled
    gba.poke16(0x0400_0062, 0xF080); // SOUND1CNT_H: volume 15, 50% duty, no envelope step
    let frequency: u16 = 1750; // 131072 / (2048 - 1750) = 439.8 Hz
    gba.poke16(0x0400_0064, 0x8000 | frequency); // SOUND1CNT_X: trigger | frequency
    for _ in 0..4 {
        gba.run_frame();
    }

    // Resample the queue to 48 kHz and take the left channel.
    let mut output = Output::new(consumer, gba.audio_rate(), 48_000);
    let bias = gba.audio_bias();
    let mut left = Vec::new();
    let mut scratch = vec![Sample::default(); 1024];
    loop {
        let n = output.fill(&mut scratch);
        if n == 0 {
            break;
        }
        left.extend(scratch[..n].iter().map(|&s| s.to_i16(bias)[0]));
    }
    assert!(left.len() > 2_000, "captured only {} samples", left.len());

    let tone = goertzel(&left, 48_000.0, 439.8);
    let elsewhere = goertzel(&left, 48_000.0, 1_000.0);
    assert!(tone > elsewhere * 10.0, "440 Hz energy {tone} vs 1000 Hz {elsewhere}");
}

/// The energy of `samples` at `frequency` (Goertzel): one DFT bin, O(n), no FFT.
fn goertzel(samples: &[i16], rate: f64, frequency: f64) -> f64 {
    let n = samples.len() as f64;
    let k = (frequency * n / rate).round();
    let w = std::f64::consts::TAU * k / n;
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0, 0.0);
    for &x in samples {
        let s0 = x as f64 + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    s1 * s1 + s2 * s2 - coeff * s1 * s2
}
