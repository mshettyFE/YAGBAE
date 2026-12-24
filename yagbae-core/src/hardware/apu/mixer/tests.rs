//! The mixer: the shares, the global volumes, the enables, the bias and the clip.

use super::super::level::{master_gain, psg_volume_gain, Gain, FULL};
use super::*;

/// The DAC's reset bias (`SOUNDBIAS`): the silence code, with a zero mix.
const BIAS: i32 = 0x200;
/// The silence code: the bias, with a zero mix.
const SILENCE: u16 = BIAS as u16;
/// One PSG channel's full-scale contribution (a quarter of the range).
const FULL_LEVEL: Level = FULL as Level;

/// The gain at maximum: master volume 7 and PSG volume 100%.
fn full_gain() -> Gain {
    master_gain(7).then(psg_volume_gain(2))
}

/// A control with the same settings on both sides, at the reset bias and at 10 bits — i.e. no
/// quantization, so these tests cover the mix arithmetic apart from the DAC depth (which has its
/// own tests below).
fn both(psg: Gain, psg_enabled: u8, fifo_enabled: u8) -> Control {
    let output = OutputMix { psg, psg_enabled, fifo_enabled };
    Control { left: output, right: output, bias: BIAS, bits: 10 }
}

/// Silence is the bias, whatever is enabled.
#[test]
fn silence_is_the_bias() {
    let control = both(full_gain(), 0xF, 0x3);
    assert_eq!(control.mix(Sources::default()), Sample { left: SILENCE, right: SILENCE });
}

/// A non-default bias lifts silence to wherever `SOUNDBIAS` puts it.
#[test]
fn a_custom_bias_lifts_silence() {
    let mut control = both(full_gain(), 0, 0);
    control.bias = 0x100;
    assert_eq!(control.mix(Sources::default()), Sample { left: 0x100, right: 0x100 });
}

/// The DAC depth keeps the top bits: a lower resolution is a coarser grid over the same range.
#[test]
fn the_dac_depth_keeps_the_top_bits() {
    assert_eq!(quantize(0x3FF, 9), 0x3FE);
    assert_eq!(quantize(0x3FF, 8), 0x3FC);
    assert_eq!(quantize(0x3FF, 7), 0x3F8);
    assert_eq!(quantize(0x3FF, 6), 0x3F0);
    assert_eq!(quantize(0x200, 6), 0x200, "silence is on every grid");
    assert_eq!(quantize(0x20F, 9), 0x20E, "the lowest bit goes");
}

/// At a 6-bit depth the mix lands on a 16-wide grid, whatever is enabled.
#[test]
fn the_dac_depth_outputs_a_grid() {
    let mut control = both(master_gain(3), 0xF, 0x3);
    control.bits = 6;
    for level in [-FULL_LEVEL, -FULL_LEVEL / 2, 0, FULL_LEVEL / 2, FULL_LEVEL] {
        let sources = Sources { psg: [level, level, 0, 0], fifo: [FULL_LEVEL, 0] };
        let out = control.mix(sources).left;
        assert_eq!(out % 16, 0, "6-bit output {out:#x} is on the 16 grid");
    }
}

/// A PSG channel spans a quarter of the range (±0x80) at maximum volume.
#[test]
fn a_psg_channel_spans_a_quarter() {
    let control = both(full_gain(), 1, 0);
    let high = Sources { psg: [FULL_LEVEL, 0, 0, 0], ..Sources::default() };
    assert_eq!(control.mix(high).left, SILENCE + 0x80);
    let low = Sources { psg: [-FULL_LEVEL, 0, 0, 0], ..Sources::default() };
    assert_eq!(control.mix(low).left, SILENCE - 0x80);
}

/// The enable bits gate each source, per side.
#[test]
fn enables_gate_a_source() {
    let sources = Sources { psg: [FULL_LEVEL, 0, 0, 0], ..Sources::default() };
    assert_eq!(both(full_gain(), 0, 0).mix(sources), Sample { left: SILENCE, right: SILENCE });
    assert_eq!(both(full_gain(), 1, 0).mix(sources), Sample { left: SILENCE + 0x80, right: SILENCE + 0x80 });

    // Only the left: the right stays silent.
    let left = OutputMix { psg: full_gain(), psg_enabled: 1, fifo_enabled: 0 };
    let right = OutputMix { psg: full_gain(), psg_enabled: 0, fifo_enabled: 0 };
    assert_eq!(Control { left, right, bias: BIAS, bits: 10 }.mix(sources), Sample { left: SILENCE + 0x80, right: SILENCE });
}

/// A FIFO's share is four PSG shares: GBATEK, ±0x200 against ±0x80.
#[test]
fn a_fifo_takes_four_psg_shares() {
    // A quarter-scale FIFO matches a full-scale PSG channel.
    let control = both(full_gain(), 0, 1);
    let fifo = Sources { fifo: [FULL_LEVEL / 4, 0], ..Sources::default() };
    assert_eq!(control.mix(fifo).left, SILENCE + 0x80);

    // Full scale is four times as far, so it clips above the silence midpoint.
    let fifo = Sources { fifo: [FULL_LEVEL, 0], ..Sources::default() };
    assert_eq!(control.mix(fifo).left, MAX as u16);
}

/// The master volume scales the PSG, per side, 0 = mute to 7 = full.
#[test]
fn the_master_volume_scales_the_psg() {
    let sources = Sources { psg: [FULL_LEVEL, 0, 0, 0], ..Sources::default() };
    let at = |master: u8| both(master_gain(master).then(psg_volume_gain(2)), 1, 0).mix(sources).left;
    assert_eq!(at(0), SILENCE, "mute");
    assert_eq!(at(7), SILENCE + 0x80, "full");
    assert_eq!(at(4), SILENCE + 0x80 * 4 / 7, "4/7");
}

/// The `SOUNDCNT_H` PSG volume scales the PSG, 25/50/100%.
#[test]
fn the_psg_volume_scales_the_psg() {
    let sources = Sources { psg: [FULL_LEVEL, 0, 0, 0], ..Sources::default() };
    let at = |volume: u8| both(master_gain(7).then(psg_volume_gain(volume)), 1, 0).mix(sources).left;
    assert_eq!(at(0), SILENCE + 0x20, "25%");
    assert_eq!(at(1), SILENCE + 0x40, "50%");
    assert_eq!(at(2), SILENCE + 0x80, "100%");
    assert_eq!(at(3), SILENCE + 0x80, "3 is Prohibited; 100%");
}

/// The enabled sources are summed, and the sum clips to the DAC's range.
#[test]
fn sources_sum_then_clip() {
    let control = both(full_gain(), 0xF, 0x3);
    let two = Sources { psg: [FULL_LEVEL, FULL_LEVEL, 0, 0], ..Sources::default() };
    assert_eq!(control.mix(two).left, SILENCE + 0x100);
    let all = Sources { psg: [FULL_LEVEL; 4], fifo: [FULL_LEVEL; 2] };
    assert_eq!(control.mix(all).left, MAX as u16, "+0x600 clips high");
    let all = Sources { psg: [-FULL_LEVEL; 4], fifo: [-FULL_LEVEL; 2] };
    assert_eq!(control.mix(all).right, MIN as u16, "-0x600 clips low");
}
