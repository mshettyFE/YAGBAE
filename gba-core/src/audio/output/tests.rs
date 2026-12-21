//! The shared output driver: filling a buffer from a queue, at ratio 1 and resampled, the
//! underrun, and a rate change.

use super::*;
use crate::audio::{Queue, Sample};

fn sample(value: u16) -> Sample {
    Sample { left: value, right: value }
}

/// At ratio 1 the output is the input, and `fill` consumes exactly what it produced.
#[test]
fn ratio_one_returns_the_input() {
    let (producer, consumer) = Queue::new(256).split();
    let input: Vec<Sample> = (0..200u16).map(|i| Sample { left: i * 5 % 1024, right: i * 11 % 1024 }).collect();
    for &sample in &input {
        producer.push(sample);
    }
    let mut output = Output::new(consumer, 32_768, 32_768);
    let mut out = vec![Sample::default(); 150];
    assert_eq!(output.fill(&mut out), 150);
    assert_eq!(out, input[..150], "ratio 1 is the identity, in order");
}

/// An empty queue produces nothing (an underrun), leaving the buffer alone.
#[test]
fn an_empty_queue_produces_nothing() {
    let (_producer, consumer) = Queue::new(16).split();
    let mut output = Output::new(consumer, 32_768, 48_000);
    let mut out = [Sample::default(); 32];
    assert_eq!(output.fill(&mut out), 0);
}

/// A partial queue fills only part of the buffer; the rest is left to the caller.
#[test]
fn a_partial_queue_fills_part_of_the_buffer() {
    let (producer, consumer) = Queue::new(64).split();
    for _ in 0..40 {
        producer.push(sample(300));
    }
    let mut output = Output::new(consumer, 32_768, 48_000);
    let mut out = [Sample::default(); 100];
    let produced = output.fill(&mut out);
    assert!(produced > 0 && produced < out.len(), "produced {produced}");
}

/// A constant survives the whole driver (queue + resampler) at every rate, up- and downsampling.
#[test]
fn a_constant_survives_every_ratio() {
    for &(dac, device) in &[(32_768u32, 48_000u32), (32_768, 32_768), (65_536, 48_000), (131_072, 44_100), (262_144, 48_000)] {
        let value = 600u16;
        let (producer, consumer) = Queue::new(32_768).split();
        for _ in 0..20_000 {
            producer.push(sample(value));
        }
        let mut output = Output::new(consumer, dac, device);
        let mut out = vec![Sample::default(); 2_000];
        let produced = output.fill(&mut out);
        assert!(produced > 1_000, "dac {dac} -> device {device}: produced only {produced}");
        // Skip the startup fade where the kernel's left half has no history.
        let worst = out[..produced].iter().skip(50).map(|s| (s.left as i32 - value as i32).abs().max((s.right as i32 - value as i32).abs())).max().unwrap_or(0);
        assert!(worst <= 2, "dac {dac} -> device {device}: worst deviation {worst}");
    }
}

/// `set_dac_rate` takes effect on the next fill.
#[test]
fn a_rate_change_updates_the_output() {
    let (producer, consumer) = Queue::new(32_768).split();
    let mut output = Output::new(consumer, 32_768, 48_000);
    output.set_dac_rate(65_536);
    assert_eq!(output.dac_rate(), 65_536);
    for _ in 0..8_000 {
        producer.push(sample(500));
    }
    let mut out = vec![Sample::default(); 1_000];
    let produced = output.fill(&mut out);
    assert!(produced > 500, "produced only {produced}");
    assert!(out[..produced].iter().skip(50).all(|s| (s.left as i32 - 500).abs() <= 2));
}
