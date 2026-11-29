//! The registers, no time yet: read-back, the reload written apart from the counter, start
//! loading the reload, byte writes.

use super::*;
use Register::{Control, Counter};

/// IO offset of timer `n`'s `register`.
fn at(n: u32, register: Register) -> u32 {
    TIMERS_FIRST + TIMER_BYTES * n + register.offset()
}

const STARTED: u16 = 1 << 7;

/// `locate` and `offset` agree: every register of every timer maps back to itself.
#[test]
fn offsets_and_registers_round_trip() {
    for n in 0..TIMERS as u32 {
        for register in [Counter, Control] {
            assert_eq!(locate(at(n, register)), (n as usize, register));
        }
    }
    assert_eq!(at(3, Control) + 1, TIMERS_LAST);
    assert_eq!(locate(0x104), (1, Counter));
}

/// `CNT_H` reads back the bits that exist (0–2, 6, 7), on every timer, timer 0's count-up bit
/// included.
#[test]
fn control_reads_back_the_bits_that_exist() {
    let mut timers = Timers::default();
    for n in 0..TIMERS as u32 {
        timers.write(at(n, Control), 0xFFFF & !STARTED, ByteMask::Both);
        assert_eq!(timers.read(at(n, Control)), 0x0047, "timer {n}");
    }
}

/// Writing `CNT_L` sets the reload, which reading doesn't show: it reads the counter. Starting
/// loads the reload into the counter.
#[test]
fn the_reload_reaches_the_counter_when_started() {
    let mut timers = Timers::default();
    timers.write(at(2, Counter), 0x1234, ByteMask::Both);
    assert_eq!(timers.read(at(2, Counter)), 0, "the counter, not the reload");
    timers.write(at(2, Control), STARTED, ByteMask::Both);
    assert_eq!(timers.read(at(2, Counter)), 0x1234);
}

/// Only start going 0 -> 1 loads the reload: a reload written while started waits (for the
/// overflow, once timers count), and restarting after a stop loads it again.
#[test]
fn only_starting_loads_the_reload() {
    let mut timers = Timers::default();
    timers.write(at(0, Counter), 0x1000, ByteMask::Both);
    timers.write(at(0, Control), STARTED, ByteMask::Both);
    timers.write(at(0, Counter), 0x2000, ByteMask::Both);
    timers.write(at(0, Control), STARTED | 1, ByteMask::Both); // still started: no reload
    assert_eq!(timers.read(at(0, Counter)), 0x1000);
    timers.write(at(0, Control), 0, ByteMask::Both);
    assert_eq!(timers.read(at(0, Counter)), 0x1000, "stopping keeps the counter");
    timers.write(at(0, Control), STARTED, ByteMask::Both);
    assert_eq!(timers.read(at(0, Counter)), 0x2000, "restarting reloads");
}

/// Byte writes: one byte of the reload, and the start bit alone in the low byte of `CNT_H`.
#[test]
fn byte_writes_change_one_byte() {
    let mut timers = Timers::default();
    timers.write(at(1, Counter), 0x1234, ByteMask::Both);
    timers.write(at(1, Counter), 0xAB00, ByteMask::High);
    timers.write(at(1, Control), STARTED, ByteMask::Low);
    assert_eq!(timers.read(at(1, Counter)), 0xAB34);
}
