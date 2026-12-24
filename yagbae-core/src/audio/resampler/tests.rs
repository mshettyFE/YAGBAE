//! The resampler: identity at ratio 1, a constant surviving every ratio, sine reconstruction,
//! the downsampling rejection, look-ahead, rate changes, and the output count.

use super::*;

fn sample(value: u16) -> Sample {
    Sample { left: value, right: value }
}

/// A sine of `amplitude` around the DAC's mid-code, sampled at `dac`, `count` samples.
fn sine_input(dac: u32, frequency: f64, amplitude: f64, count: u32) -> Vec<Sample> {
    (0..count)
        .map(|k| {
            let value = 512.0 + amplitude * (std::f64::consts::TAU * frequency * k as f64 / dac as f64).sin();
            sample(value.round().clamp(0.0, 1023.0) as u16)
        })
        .collect()
}

/// Push `input`, then drain every output the resampler can produce.
fn resample(resampler: &mut Resampler, input: &[Sample]) -> Vec<Sample> {
    for &sample in input {
        resampler.push(sample);
    }
    std::iter::from_fn(|| resampler.next()).collect()
}

/// `next` waits until the kernel's look-ahead is buffered.
#[test]
fn waits_for_lookahead() {
    let mut resampler = Resampler::new(32_768, 48_000);
    for _ in 0..8 {
        resampler.push(sample(1));
    }
    assert_eq!(resampler.next(), None, "the kernel's right side isn't buffered yet");
    resampler.push(sample(1));
    assert!(resampler.next().is_some(), "the ninth sample completes the first window");
}

/// At ratio 1 the kernel is the identity: integer offsets hit the `sinc`'s zeros, so each
/// output is the input sample exactly.
#[test]
fn ratio_one_is_identity() {
    let mut resampler = Resampler::new(32_768, 32_768);
    let input: Vec<Sample> = (0..64u16).map(|i| Sample { left: i * 7 % 1024, right: i * 13 % 1024 }).collect();
    let out = resample(&mut resampler, &input);
    assert!(out.len() >= 56, "produced only {}", out.len());
    for (i, &sample) in out.iter().enumerate() {
        assert_eq!(sample, input[i], "output {i}");
    }
}

/// A constant input stays constant at every ratio (the `1/rho` normalisation): the sum of the
/// kernel's weights is 1 whether up- or downsampling.
#[test]
fn a_constant_survives_every_ratio() {
    for &(dac, device) in &[(32_768u32, 48_000u32), (32_768, 32_768), (65_536, 44_100), (131_072, 48_000), (262_144, 48_000), (262_144, 44_100)] {
        let value = 600u16;
        let mut resampler = Resampler::new(dac, device);
        for _ in 0..2_000 {
            resampler.push(sample(value));
        }
        let mut out = Vec::new();
        while let Some(sample) = resampler.next() {
            out.push(sample);
        }
        assert!(out.len() > 100, "dac {dac} -> device {device}: only {} outputs", out.len());
        // Skip the startup fade: until the position passes the kernel's half-width there is no
        // left history to sum, so the first few outputs ramp in.
        let worst = out.iter().skip(100).map(|s| (s.left as i32 - value as i32).abs().max((s.right as i32 - value as i32).abs())).max().unwrap_or(0);
        assert!(worst <= 2, "dac {dac} -> device {device}: worst deviation {worst}");
    }
}

/// A low sine is reconstructed: each output matches the sine at the device's rate, up to the
/// kernel's ripple and rounding.
#[test]
fn reconstructs_a_low_sine() {
    let (dac, device) = (32_768, 48_000);
    let (frequency, amplitude) = (1_000.0, 200.0);
    let mut resampler = Resampler::new(dac, device);
    let out = resample(&mut resampler, &sine_input(dac, frequency, amplitude, 4_000));
    assert!(out.len() > 4_000, "produced only {}", out.len());
    let mut worst = 0.0f64;
    for (m, sample) in out.iter().enumerate().take(out.len() - 200).skip(200) {
        let expected = 512.0 + amplitude * (std::f64::consts::TAU * frequency * m as f64 / device as f64).sin();
        worst = worst.max((sample.left as f64 - expected).abs());
    }
    assert!(worst < 8.0, "worst error {worst}");
}

/// A sine's output amplitude over the steady middle, for the downsampling check.
fn output_amplitude(dac: u32, device: u32, frequency: f64, amplitude: f64) -> f64 {
    let mut resampler = Resampler::new(dac, device);
    let out = resample(&mut resampler, &sine_input(dac, frequency, amplitude, dac / 20));
    let window = &out[out.len() / 4..out.len() * 3 / 4];
    let mean = window.iter().map(|s| s.left as f64).sum::<f64>() / window.len() as f64;
    window.iter().map(|s| (s.left as f64 - mean).abs()).fold(0.0, f64::max)
}

/// The downsampling path: a high `SOUNDBIAS` rate into a 48 kHz device must low-pass at 24 kHz
/// before decimating, so content above it is filtered rather than folded back in.
#[test]
fn downsampling_rejects_above_the_output_nyquist() {
    let (dac, device) = (262_144, 48_000);
    let amplitude = 200.0;
    let low = output_amplitude(dac, device, 5_000.0, amplitude);
    let high = output_amplitude(dac, device, 35_000.0, amplitude);
    assert!(low > amplitude * 0.8, "5 kHz is inside the band and should survive: {low}");
    assert!(high < amplitude * 0.15, "35 kHz is above the 24 kHz Nyquist and should be filtered: {high}");
}

/// Rewriting `SOUNDBIAS` mid-stream changes the ratio; the buffered input and the constants
/// carry over.
#[test]
fn a_rate_change_takes_effect() {
    let mut resampler = Resampler::new(32_768, 48_000);
    assert!((resampler.ratio() - 32_768.0 / 48_000.0).abs() < 1e-12);
    resampler.set_dac_rate(65_536);
    assert!((resampler.ratio() - 65_536.0 / 48_000.0).abs() < 1e-12);
    for _ in 0..4_000 {
        resampler.push(sample(700));
    }
    let out = std::iter::from_fn(|| resampler.next()).collect::<Vec<_>>();
    assert!(out.len() > 1_000, "produced only {}", out.len());
    // Skip the startup fade (see `a_constant_survives_every_ratio`).
    for out in out.iter().skip(100) {
        assert!((out.left as i32 - 700).abs() <= 2, "{}", out.left);
    }
}

/// The number of outputs tracks `1/ratio`, within the kernel's one-time look-ahead.
#[test]
fn output_count_follows_the_ratio() {
    let mut resampler = Resampler::new(32_768, 48_000);
    let count = 10_000u32;
    for _ in 0..count {
        resampler.push(sample(0));
    }
    let produced = std::iter::from_fn(|| resampler.next()).count();
    let expected = count as f64 / resampler.ratio();
    assert!((produced as f64 - expected).abs() < 20.0, "produced {produced}, expected about {expected}");
}
