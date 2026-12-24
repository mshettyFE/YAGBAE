//! The sweep: the pacing, the increase/decrease shift, and the overflow that stops a channel.

use super::*;

/// A `SOUND1CNT_L` value: shift in bits 4-6, decrease in bit 3, time in bits 0-2.
fn control(shift: u16, decreasing: bool, time: u16) -> u16 {
    shift << 4 | (decreasing as u16) << 3 | time
}

/// Time 0 turns the sweep off.
#[test]
fn time_zero_is_off() {
    let mut sweep = Sweep::default();
    sweep.restart(0x400, control(3, false, 0));
    assert_eq!(sweep.step(), Effect::None);
}

/// Shift 0 sweeps nothing, though the timer still runs.
#[test]
fn shift_zero_sweeps_nothing() {
    let mut sweep = Sweep::default();
    sweep.restart(0x400, control(0, false, 1));
    assert_eq!(sweep.step(), Effect::None);
}

/// The shift happens after `time` ticks: increase adds `frequency >> shift`.
#[test]
fn increases_after_time() {
    let mut sweep = Sweep::default();
    sweep.restart(0x400, control(1, false, 1));
    assert_eq!(sweep.step(), Effect::Frequency(0x600), "+ 0x400>>1");
}

/// Decrease subtracts.
#[test]
fn decreases_after_time() {
    let mut sweep = Sweep::default();
    sweep.restart(0x400, control(2, true, 1));
    assert_eq!(sweep.step(), Effect::Frequency(0x300), "- 0x400>>2");
}

/// A time of `n` waits `n` ticks before each shift, and each shift is measured against the last.
#[test]
fn waits_the_time() {
    let mut sweep = Sweep::default();
    sweep.restart(0x400, control(2, false, 3));
    for _ in 0..2 {
        assert_eq!(sweep.step(), Effect::None, "not yet");
    }
    assert_eq!(sweep.step(), Effect::Frequency(0x500), "third tick: +0x100");
    for _ in 0..2 {
        assert_eq!(sweep.step(), Effect::None, "not yet again");
    }
    assert_eq!(sweep.step(), Effect::Frequency(0x640), "against the new 0x500: +0x140");
}

/// Reaching the top of the frequency field disables the channel.
#[test]
fn overflow_disables() {
    let mut sweep = Sweep::default();
    sweep.restart(0x700, control(1, false, 1)); // 0x700 + 0x380 = 0xA80
    assert_eq!(sweep.step(), Effect::Disable);
}
