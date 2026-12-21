//! The APU registers: reset values, which bits are writable and readable, byte writes, Wave
//! RAM, the FIFOs, and the `SOUNDCNT_X` / `SOUNDCNT_H` side effects.

use super::*;
use super::sample_clocks::{noise_reload, square_reload, wave_reload};

/// `Apu::write` with a throwaway scheduler: these register tests don't exercise the sample
/// event's timing.
fn write(apu: &mut Apu, offset: u32, value: u16, mask: ByteMask) {
    apu.write(offset, value, mask, &mut crate::hardware::scheduler::Scheduler::default());
}

/// An APU with sound on, so the PSG registers (`0x060`-`0x080`) aren't gated.
fn enabled() -> Apu {
    let mut apu = Apu::default();
    write(&mut apu, SOUNDCNT_X, MASTER_ENABLE.mask(), ByteMask::Both);
    apu
}

const SOUND1CNT_L: u32 = 0x060;
const SOUND1CNT_H: u32 = 0x062;
const SOUND1CNT_X: u32 = 0x064;
const SOUND2CNT_L: u32 = 0x068;
const SOUND2CNT_H: u32 = 0x06C;
const SOUND3CNT_L: u32 = 0x070;
const SOUND3CNT_H: u32 = 0x072;
const SOUND3CNT_X: u32 = 0x074;
const SOUND4CNT_L: u32 = 0x078;
const SOUND4CNT_H: u32 = 0x07C;
const WAVE0_L: u32 = 0x090;
const FIFO_A_L: u32 = 0x0A0;
const FIFO_A_H: u32 = 0x0A2;
const FIFO_B_L: u32 = 0x0A4;

/// Every control halfword at `offset`, in order.
fn offsets(first: u32, last: u32) -> impl Iterator<Item = u32> {
    (first..=last).step_by(2)
}

/// `apu`'s FIFO `a`'s bytes, oldest first.
fn drain(fifo: &mut Fifo) -> Vec<u8> {
    std::iter::from_fn(|| fifo.pop()).collect()
}

/// Power-on: `SOUNDBIAS` alone is non-zero; the rest of the block reads 0.
#[test]
fn reset_defaults_to_soundbias_only() {
    let apu = Apu::default();
    assert_eq!(apu.read(SOUNDBIAS), 0x0200);
    for offset in offsets(CONTROL_FIRST, CONTROL_LAST).filter(|&offset| offset != SOUNDBIAS) {
        assert_eq!(apu.read(offset), 0, "at {offset:#x}");
    }
    for offset in offsets(WAVE_FIRST, WAVE_LAST).chain(offsets(FIFO_FIRST, FIFO_LAST)) {
        assert_eq!(apu.read(offset), 0, "at {offset:#x}");
    }
}

/// `SOUNDBIAS`'s bias field (bits 1-9) reaches the mixer, in units of 2: silence sits at it.
#[test]
fn soundbias_bias_reaches_the_mixer() {
    let mut apu = Apu::default();
    assert_eq!(apu.mixer().bias, 0x200, "the reset bias is the output's midpoint");
    write(&mut apu, SOUNDBIAS, 0x0100, ByteMask::Both);
    assert_eq!(apu.mixer().bias, 0x100, "a lower bias moves silence down");
}

/// The snapshot (`device apu`): the control registers, the master enable, the DAC's rate and
/// bias, a triggered channel, and a queued FIFO byte.
#[test]
fn the_snapshot_reports_the_state() {
    let mut apu = enabled();
    write(&mut apu, SOUNDCNT_L, 0xFF77, ByteMask::Both);
    write(&mut apu, SOUND1CNT_X, TRIGGER.mask() | 0x0123, ByteMask::Both);
    write(&mut apu, FIFO_A_L, 0x0012, ByteMask::Low);
    let state = apu.state();
    assert!(state.enabled);
    assert_eq!(state.soundcnt_l, 0xFF77);
    assert_eq!(state.rate, 32_768);
    assert_eq!(state.bias, 0x200);
    assert!(state.channels[0].playing, "channel 1 was triggered");
    assert_eq!(state.channels[0].frequency, 0x0123, "the frequency, without the trigger");
    assert!(state.channels[1].reload > 0, "channel 2's clock");
    assert_eq!(state.fifos[0].queued, 1);
    assert_eq!(state.fifos[1].queued, 0);
}

/// `SOUNDBIAS`'s amplitude resolution sets the DAC depth: 9, 8, 7 or 6 bits.
#[test]
fn soundbias_resolution_sets_the_dac_depth() {
    let mut apu = Apu::default();
    assert_eq!(apu.mixer().bits, 9, "the reset is 9-bit");
    write(&mut apu, SOUNDBIAS, 3 << 14, ByteMask::Both);
    assert_eq!(apu.mixer().bits, 6);
}

/// A write of all ones leaves each control register's bits that exist
#[test]
fn control_registers_keep_the_bits_that_exist() {
    let cases = [
        (SOUND1CNT_L, 0x007F),
        (SOUND1CNT_H, 0xFFC0),
        (SOUND1CNT_X, 0x4000),
        (SOUND2CNT_L, 0xFFC0),
        (SOUND2CNT_H, 0x4000),
        (SOUND3CNT_L, 0x00E0),
        (SOUND3CNT_H, 0xE000),
        (SOUND3CNT_X, 0x4000),
        (SOUND4CNT_L, 0xFF00),
        (SOUND4CNT_H, 0x40FF),
        (SOUNDCNT_L, 0xFF77),
        (SOUNDCNT_H, 0x770F),
        (SOUNDCNT_X, 0x0080),
        (SOUNDBIAS, 0xC3FE),
    ];
    for (offset, mask) in cases {
        let mut apu = enabled();
        write(&mut apu, offset, 0xFFFF, ByteMask::Both);
        assert_eq!(apu.read(offset), mask, "at {offset:#x}");
    }
}

/// Unused halfwords (the gaps in the block) drop writes and read 0.
#[test]
fn unused_registers_drop_writes_and_read_zero() {
    let mut apu = Apu::default();
    for offset in [0x066, 0x06A, 0x06E, 0x076, 0x07A, 0x07E, 0x086, 0x08A, 0x08C, 0x08E] {
        write(&mut apu, offset, 0xFFFF, ByteMask::Both);
        assert_eq!(apu.read(offset), 0, "at {offset:#x}");
    }
}

/// A byte write touches only its byte, of the bits that exist (`SOUNDCNT_L` bit 3 doesn't).
#[test]
fn byte_writes_merge_into_the_halfword() {
    let mut apu = enabled();
    write(&mut apu, SOUNDCNT_L, 0x000F, ByteMask::Low);
    assert_eq!(apu.read(SOUNDCNT_L), 0x0007, "bit 3 isn't writable");
    write(&mut apu, SOUNDCNT_L, 0xDD00, ByteMask::High);
    assert_eq!(apu.read(SOUNDCNT_L), 0xDD07);
}

/// `SOUNDCNT_X`'s status bits (0–3) are read-only: they come from the channels, not a write.
#[test]
fn soundcnt_x_status_bits_are_read_only() {
    let mut apu = Apu::default();
    write(&mut apu, SOUNDCNT_X, 0x000F, ByteMask::Both);
    assert_eq!(apu.read(SOUNDCNT_X), 0x0000);
}

/// Wave RAM round-trips through the APU's window (the two banks and the rotation are
/// `wave.rs`).
#[test]
fn wave_ram_round_trips() {
    let mut apu = Apu::default();
    for offset in offsets(WAVE_FIRST, WAVE_LAST) {
        write(&mut apu, offset, 0x1000 | offset as u16, ByteMask::Both);
    }
    for offset in offsets(WAVE_FIRST, WAVE_LAST) {
        assert_eq!(apu.read(offset), 0x1000 | offset as u16, "at {offset:#x}");
    }
}

/// `SOUND3CNT_L` bit 6 drives `wave.rs`: it selects the played bank, so the APU's window
/// reaches the other one.
#[test]
fn wave_ram_bank_select_reaches_the_window() {
    let mut apu = Apu::default();
    write(&mut apu, SOUNDCNT_X, MASTER_ENABLE.mask(), ByteMask::Both); // enable
    write(&mut apu, WAVE0_L, 0x1111, ByteMask::Both); // bit 6 clear: window -> bank 1
    write(&mut apu, SOUND3CNT_L, WAVE_BANK.mask(), ByteMask::Both); // bit 6 set: window -> bank 0
    assert_eq!(apu.read(WAVE0_L), 0, "bank 0 is empty");
    write(&mut apu, WAVE0_L, 0x2222, ByteMask::Both);
    write(&mut apu, SOUND3CNT_L, 0, ByteMask::Both);
    assert_eq!(apu.read(WAVE0_L), 0x1111);
}

/// A write to a FIFO queues its bytes little-endian (Data0 first); status/control bits don't
/// leak into it, and a read is 0.
#[test]
fn fifo_writes_push_little_endian_bytes() {
    let mut apu = Apu::default();
    write(&mut apu, FIFO_A_L, 0x1234, ByteMask::Both);
    write(&mut apu, FIFO_A_H, 0xAABB, ByteMask::Both);
    assert_eq!(apu.read(FIFO_A_L), 0, "write-only");
    assert_eq!(drain(&mut apu.fifo_a), [0x34, 0x12, 0xBB, 0xAA]);
    assert_eq!(drain(&mut apu.fifo_b), [], "A's write didn't reach B");
}

/// A byte write queues just its byte.
#[test]
fn fifo_byte_writes_push_one_byte() {
    let mut apu = Apu::default();
    write(&mut apu, FIFO_A_L, 0x0055, ByteMask::Low);
    write(&mut apu, FIFO_A_H, 0x6600, ByteMask::High);
    assert_eq!(drain(&mut apu.fifo_a), [0x55, 0x66]);
}

/// `SOUNDCNT_H` bits 11 and 15 reset their FIFO; they aren't stored.
#[test]
fn soundcnt_h_reset_bits_clear_the_fifos() {
    let mut apu = Apu::default();
    write(&mut apu, FIFO_A_L, 0x0102, ByteMask::Both);
    write(&mut apu, FIFO_B_L, 0x0304, ByteMask::Both);
    write(&mut apu, SOUNDCNT_H, FIFO_A_RESET.mask(), ByteMask::Both);
    assert_eq!(apu.read(SOUNDCNT_H), 0, "the reset bits aren't stored");
    assert_eq!(drain(&mut apu.fifo_a), [], "A reset");
    assert_eq!(drain(&mut apu.fifo_b), [0x04, 0x03], "B untouched");
    write(&mut apu, SOUNDCNT_H, FIFO_B_RESET.mask(), ByteMask::Both);
    assert_eq!(drain(&mut apu.fifo_b), [], "B reset");
}

/// Clearing the master enable resets the PSG registers (`0x060`–`0x080`) and `SOUNDCNT_H`'s
/// low byte, but leaves `SOUNDBIAS`, Wave RAM and the FIFOs.
#[test]
fn clearing_the_master_enable_resets_the_psg_registers() {
    let mut apu = enabled();
    write(&mut apu, SOUND1CNT_L, 0x007F, ByteMask::Both);
    // Wave RAM's window follows the played bank: write it before selecting a bank, so it lands
    // in bank 1 (the window the sound-off state reaches).
    write(&mut apu, WAVE0_L, 0xABCD, ByteMask::Both);
    write(&mut apu, SOUND3CNT_L, 0x00E0, ByteMask::Both);
    write(&mut apu, SOUNDCNT_L, 0xFF77, ByteMask::Both);
    write(&mut apu, SOUNDCNT_H, 0x770F, ByteMask::Both);
    write(&mut apu, SOUNDBIAS, 0xC3FE, ByteMask::Both);
    write(&mut apu, FIFO_A_L, 0x1234, ByteMask::Both);
    assert_eq!(apu.read(SOUND1CNT_L), 0x007F, "set while sound is on");

    write(&mut apu, SOUNDCNT_X, 0x0000, ByteMask::Both);

    for offset in offsets(CONTROL_FIRST, SOUNDCNT_L) {
        assert_eq!(apu.read(offset), 0, "PSG register {offset:#x} cleared");
    }
    assert_eq!(apu.read(SOUNDCNT_H), 0x7700, "SOUNDCNT_H keeps its high byte");
    assert_eq!(apu.read(SOUNDBIAS), 0xC3FE, "SOUNDBIAS is kept");
    assert_eq!(apu.read(WAVE0_L), 0xABCD, "Wave RAM is kept");
    assert_eq!(drain(&mut apu.fifo_a), [0x34, 0x12], "the FIFO is kept");
}

/// Enabling sound keeps what the PSG registers hold.
#[test]
fn setting_the_master_enable_keeps_the_psg_registers() {
    let mut apu = enabled();
    write(&mut apu, SOUND1CNT_L, 0x007F, ByteMask::Both);
    write(&mut apu, SOUNDCNT_X, MASTER_ENABLE.mask(), ByteMask::Both); // enable again: no clear
    assert_eq!(apu.read(SOUND1CNT_L), 0x007F);
    assert_eq!(apu.read(SOUNDCNT_X), 0x0080);
}

/// While sound is off, the PSG registers are gated: writes ignored, reads 0. `SOUNDCNT_H`,
/// `SOUNDCNT_X` and `SOUNDBIAS` are not gated.
#[test]
fn the_psg_registers_are_gated_while_sound_is_off() {
    let mut apu = Apu::default();
    write(&mut apu, SOUND1CNT_L, 0x007F, ByteMask::Both);
    write(&mut apu, SOUNDCNT_L, 0xFF77, ByteMask::Both);
    assert_eq!(apu.read(SOUND1CNT_L), 0, "the write was ignored");
    assert_eq!(apu.read(SOUNDCNT_L), 0, "the write was ignored");
    write(&mut apu, SOUNDCNT_H, 0x770F, ByteMask::Both);
    write(&mut apu, SOUNDBIAS, 0xC3FE, ByteMask::Both);
    assert_eq!(apu.read(SOUNDCNT_H), 0x770F, "not gated");
    assert_eq!(apu.read(SOUNDBIAS), 0xC3FE, "not gated");
}

/// Through the bus: the sound block is owned now, so it no longer shows up as missing
/// hardware, while the gap before it still does.
#[test]
fn the_bus_routes_sound_registers_to_the_apu() {
    use crate::bus::Access::NonSeq;
    use crate::bus::Bus;
    use crate::hardware::Hardware;

    let mut hw = Hardware::default();
    hw.write16(0x0400_0084, 0x0080, NonSeq); // sound on: the PSG registers aren't gated
    hw.write16(0x0400_0060, 0xFFFF, NonSeq);
    assert_eq!(hw.read16(0x0400_0060, NonSeq).value, 0x007F);

    hw.enable_profile();
    hw.write16(0x0400_0060, 1, NonSeq); // the APU: implemented
    hw.write16(0x0400_0058, 1, NonSeq); // the gap: still unimplemented
    let missing: Vec<u32> = hw.missing_hardware().entries.into_iter().map(|(key, _)| key.address).collect();
    assert_eq!(missing, [0x0400_0058]);
}

/// `SOUND4CNT_H`'s trigger (bit 15) reseeds channel 4's noise counter.
#[test]
fn the_noise_trigger_resets_the_counter() {
    let mut apu = enabled();
    for _ in 0..10 {
        apu.ch4.step(false);
    }
    write(&mut apu, SOUND4CNT_H, TRIGGER.mask(), ByteMask::Both);
    assert_eq!(apu.ch4, super::Noise::default(), "the trigger reseeded the counter");
}

/// Channels 1 and 2's triggers (bit 15) return their duty phase to step 0.
#[test]
fn the_square_triggers_reset_the_phase() {
    let mut apu = enabled();
    for _ in 0..5 {
        apu.ch1.step(2);
        apu.ch2.step(2);
    }
    write(&mut apu, SOUND1CNT_X, TRIGGER.mask(), ByteMask::Both);
    write(&mut apu, SOUND2CNT_H, TRIGGER.mask(), ByteMask::Both);
    assert_eq!(apu.ch1, super::Square::default(), "channel 1");
    assert_eq!(apu.ch2, super::Square::default(), "channel 2");
}

/// A trigger loads the square/noise envelope's initial volume from its control register.
#[test]
fn triggers_load_the_envelopes() {
    let mut apu = enabled();
    write(&mut apu, SOUND1CNT_H, 0xA000, ByteMask::Both); // initial volume 10 (bits 12–15)
    write(&mut apu, SOUND1CNT_X, TRIGGER.mask(), ByteMask::Both);
    assert_eq!(apu.ch1.volume(), 10);

    write(&mut apu, SOUND2CNT_L, 0x5000, ByteMask::Both); // initial volume 5
    write(&mut apu, SOUND2CNT_H, TRIGGER.mask(), ByteMask::Both);
    assert_eq!(apu.ch2.volume(), 5);

    write(&mut apu, SOUND4CNT_L, 0x7000, ByteMask::Both); // initial volume 7
    write(&mut apu, SOUND4CNT_H, TRIGGER.mask(), ByteMask::Both);
    assert_eq!(apu.ch4.volume(), 7);
}

/// The wave and FIFO gain accessors read their registers.
#[test]
fn gains_read_the_registers() {
    let mut apu = enabled();
    write(&mut apu, SOUND3CNT_H, 2 << 13, ByteMask::Both); // wave volume 50%
    assert_eq!(apu.wave_gain(), super::level::wave_gain(2, false));
    write(&mut apu, SOUND3CNT_H, 1 << 15, ByteMask::Both); // forced 75%
    assert_eq!(apu.wave_gain(), super::level::wave_gain(0, true));

    write(&mut apu, SOUNDCNT_H, 1 << 2, ByteMask::Both); // FIFO A 100%, B 50%
    assert_eq!(apu.fifo_gain(0), super::level::fifo_gain(true));
    assert_eq!(apu.fifo_gain(1), super::level::fifo_gain(false));
}

/// A frequency write updates the matching sample clock's reload.
#[test]
fn frequency_writes_update_the_clocks() {
    let mut apu = enabled();
    write(&mut apu, SOUND1CNT_X, 0x0123, ByteMask::Both);
    assert_eq!(apu.clocks.square(0).reload(), square_reload(0x0123));
    write(&mut apu, SOUND2CNT_H, 0x0456, ByteMask::Both);
    assert_eq!(apu.clocks.square(1).reload(), square_reload(0x0456));
    write(&mut apu, SOUND3CNT_X, 0x0789, ByteMask::Both);
    assert_eq!(apu.clocks.wave().reload(), wave_reload(0x0789));
    write(&mut apu, SOUND4CNT_H, 0x0053, ByteMask::Both); // ratio 3, shift 5
    assert_eq!(apu.clocks.noise().reload(), noise_reload(3, 5));
}

/// The mixer's control is read from `SOUNDCNT_L` and `SOUNDCNT_H`: the per-side PSG gain and
/// enables, and the per-side FIFO enables.
#[test]
fn the_mixer_reads_the_control_registers() {
    use super::level::{master_gain, psg_volume_gain};

    let mut apu = enabled();
    write(&mut apu, SOUNDCNT_L, 0xFF57, ByteMask::Both); // right master 7, left master 5, all enables
    write(&mut apu, SOUNDCNT_H, 0x1306, ByteMask::Both); // PSG/A 100%, A right+left, B right
    let control = apu.mixer();

    assert_eq!(control.right.psg, master_gain(7).then(psg_volume_gain(2)));
    assert_eq!(control.left.psg, master_gain(5).then(psg_volume_gain(2)));
    assert_eq!(control.right.psg_enabled, 0xF);
    assert_eq!(control.left.psg_enabled, 0xF);
    assert_eq!(control.right.fifo_enabled, 0b11, "A and B right");
    assert_eq!(control.left.fifo_enabled, 0b01, "A left only");
}

/// A timer's overflow moves one byte from the FIFO selected on it, and an empty FIFO repeats
/// its last byte. The other timer's FIFO is left alone.
#[test]
fn a_timer_overflow_clocks_the_fifo() {
    let mut apu = Apu::default();
    write(&mut apu, FIFO_A_L, 0x34, ByteMask::Low); // one byte queued
    apu.timer_overflow(0, &mut Dma::default()); // A defaults to timer 0
    assert_eq!(apu.fifo_samples[0], 0x34, "moved to the circuit");
    apu.timer_overflow(0, &mut Dma::default());
    assert_eq!(apu.fifo_samples[0], 0x34, "empty: repeats");

    write(&mut apu, SOUNDCNT_H, 1u16 << 10, ByteMask::Both); // A now on timer 1
    write(&mut apu, FIFO_A_L, 0x56, ByteMask::Low);
    apu.timer_overflow(0, &mut Dma::default());
    assert_eq!(apu.fifo_samples[0], 0x34, "timer 0 no longer clocks A");
    apu.timer_overflow(1, &mut Dma::default());
    assert_eq!(apu.fifo_samples[0], 0x56, "timer 1 does");
}

/// Resetting a FIFO drops its replay byte too.
#[test]
fn a_fifo_reset_clears_the_replay_byte() {
    let mut apu = Apu::default();
    write(&mut apu, FIFO_A_L, 0x34, ByteMask::Low);
    apu.timer_overflow(0, &mut Dma::default());
    assert_eq!(apu.fifo_samples[0], 0x34);
    write(&mut apu, SOUNDCNT_H, FIFO_A_RESET.mask(), ByteMask::Both);
    assert_eq!(apu.fifo_samples[0], 0, "reset");
}

/// A half-empty FIFO asks its DMA channel (DMA1 for A) to refill.
#[test]
fn a_half_empty_fifo_requests_a_dma_refill() {
    let mut apu = Apu::default();
    let mut dma = Dma::default();
    // DMA1's CNT_H: Repeat + Special + enable. It waits for a request.
    dma.write(0x0C6, (1u16 << 9) | (3 << 12) | (1 << 15), ByteMask::Both);
    assert!(dma.next().is_none(), "waiting for a request");
    apu.timer_overflow(0, &mut dma); // FIFO A is empty, so half-empty, so it asks
    assert!(dma.next().is_some(), "DMA1 now wants the bus");
}

/// Timing through `Hardware`: the frame sequencer stepping the envelopes, and the two scheduler
/// modes handling the same events.
mod clocked {
    use crate::bus::Bus;
    use crate::hardware::apu::ApuEvent;
    use crate::hardware::clocked::Timing;
    use crate::hardware::Hardware;
    use crate::state::Event;
    use crate::test_rng::{seeded, RngExt};
    use crate::trace::{TimelineCapacity, TimelineKind};

    const IO: u32 = 0x0400_0000;
    const SOUND1CNT_L: u32 = IO + 0x060;
    const SOUND1CNT_H: u32 = IO + 0x062;
    const SOUND1CNT_X: u32 = IO + 0x064;
    const SOUND3CNT_L: u32 = IO + 0x070;
    const SOUND3CNT_H: u32 = IO + 0x072;
    const SOUND3CNT_X: u32 = IO + 0x074;
    const SOUND4CNT_L: u32 = IO + 0x078;
    const SOUND4CNT_H: u32 = IO + 0x07C;
    const SOUNDCNT_L: u32 = IO + 0x080;
    const SOUNDCNT_H: u32 = IO + 0x082;
    const SOUNDCNT_X: u32 = IO + 0x084;
    const SOUNDBIAS: u32 = IO + 0x088;
    const FIFO_A_L: u32 = IO + 0x0A0;
    const TM0CNT_L: u32 = IO + 0x100;
    const TM0CNT_H: u32 = IO + 0x102;
    const DMA1_SAD: u32 = IO + 0x0BC;
    const DMA1_DAD: u32 = IO + 0x0C0;
    const DMA1_CNT_H: u32 = IO + 0x0C6;
    const IWRAM: u32 = 0x0300_0000;
    /// A channel control's bit 15: (re)start.
    const TRIGGER: u16 = 0x8000;
    /// `SOUNDCNT_X` bit 7: the master enable.
    const ENABLE: u16 = 0x0080;
    /// An envelope: initial volume 5, step time 1, decreasing.
    const ENVELOPE: u16 = 5 << 12 | 1 << 8;
    /// The frame sequencer's period, written out so a wrong constant can't agree with itself.
    const FRAME_CYCLES: u64 = 32768;

    /// Move time to `t` and run what's due, as at a sync point.
    fn run_to(hw: &mut Hardware, t: u64) {
        let mut cycles = t - hw.now();
        while cycles > 0 {
            let step = cycles.min(u32::MAX as u64);
            hw.internal_cycles(step as u32);
            cycles -= step;
        }
        hw.run_due_events();
    }

    /// Random sync times over `frames` frames: mostly short gaps, sometimes up to two frames.
    fn sync_times(seed: u64, frames: u64) -> Vec<u64> {
        let frame = 1232 * 228;
        let mut rng = seeded(seed);
        let mut times = Vec::new();
        let mut t = 0;
        while t < frames * frame {
            t += if rng.random_range(0..10) == 0 { rng.random_range(0..2 * frame) } else { rng.random_range(1..2000) };
            times.push(t);
        }
        times
    }

    /// Enable sound and start channels 1 and 4 on a decreasing envelope.
    fn envelopes(hw: &mut Hardware) {
        hw.poke(SOUNDCNT_X, ENABLE); // sound on first: the PSG registers are gated while off
        hw.poke(SOUND1CNT_H, ENVELOPE);
        hw.poke(SOUND1CNT_X, TRIGGER);
        hw.poke(SOUND4CNT_L, ENVELOPE);
        hw.poke(SOUND4CNT_H, TRIGGER);
    }

    /// Enable sound and start channel 1 (envelope, a short length, a sweep) and channel 4
    /// (envelope, a short length).
    fn channels(hw: &mut Hardware) {
        hw.poke(SOUNDCNT_X, ENABLE);
        hw.poke(SOUND1CNT_H, ENVELOPE | 0x3E); // length data 62 -> counter 2
        hw.poke(SOUND1CNT_L, 1u16 << 4 | 1); // sweep: shift 1, time 1, increase
        hw.poke(SOUND1CNT_X, TRIGGER | 1 << 14 | 0x400); // trigger, length flag, frequency
        hw.poke(SOUND4CNT_L, ENVELOPE | 0x3E);
        hw.poke(SOUND4CNT_H, TRIGGER | 1 << 14);
    }

    /// The frame sequencer clocks the envelope on step 7, once per 8 ticks: 8 * 32768 cycles.
    #[test]
    fn the_frame_sequencer_steps_the_envelope() {
        let mut hw = Hardware::new(Timing::Scheduling);
        envelopes(&mut hw);
        assert_eq!(hw.state.apu.ch1.volume(), 5);
        assert_eq!(hw.state.apu.ch4.volume(), 5);

        run_to(&mut hw, 7 * FRAME_CYCLES);
        assert_eq!(hw.state.apu.ch1.volume(), 5, "step 6, not the envelope's step 7");
        run_to(&mut hw, 8 * FRAME_CYCLES);
        assert_eq!(hw.state.apu.ch1.volume(), 4, "one envelope step");
        assert_eq!(hw.state.apu.ch4.volume(), 4);
        run_to(&mut hw, 16 * FRAME_CYCLES);
        assert_eq!(hw.state.apu.ch1.volume(), 3, "two envelope steps");
    }

    /// While the master enable is clear the sequencer ticks but nothing steps.
    #[test]
    fn the_sequencer_does_nothing_while_disabled() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.poke(SOUNDCNT_X, ENABLE); // trigger while on (writes are gated while off)
        hw.poke(SOUND1CNT_H, ENVELOPE);
        hw.poke(SOUND1CNT_X, TRIGGER);
        assert_eq!(hw.state.apu.ch1.volume(), 5);
        hw.poke(SOUNDCNT_X, 0u16); // now disable
        run_to(&mut hw, 32 * FRAME_CYCLES);
        assert_eq!(hw.state.apu.ch1.volume(), 5, "disabled: the envelope didn't step");
    }

    /// The length clocks at 256 Hz (frame-sequencer steps 0, 2, 4, 6). A counter of 2 expires
    /// at the third tick (t = 3 * 32768): the channel stops and its status bit clears.
    #[test]
    fn length_expiry_stops_a_channel() {
        let mut hw = Hardware::new(Timing::Scheduling);
        channels(&mut hw);
        assert_eq!(hw.peek::<u16>(SOUNDCNT_X) & 0xF, 0b1001, "channels 1 and 4 on");

        run_to(&mut hw, 2 * FRAME_CYCLES);
        assert_eq!(hw.peek::<u16>(SOUNDCNT_X) & 0xF, 0b1001, "one length tick in");
        run_to(&mut hw, 3 * FRAME_CYCLES);
        assert_eq!(hw.peek::<u16>(SOUNDCNT_X) & 0xF, 0b0000, "both lengths expired");
    }

    /// The wave channel's length max is 256, not 64.
    #[test]
    fn the_wave_length_is_256() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.poke(SOUNDCNT_X, ENABLE);
        hw.poke(SOUND3CNT_L, 1u16 << 7); // playback on
        hw.poke(SOUND3CNT_H, 254u16); // length data 254 -> counter 2
        hw.poke(SOUND3CNT_X, TRIGGER | 1 << 14);
        assert_eq!(hw.peek::<u16>(SOUNDCNT_X) & 0xF, 0b0100, "channel 3 on");
        run_to(&mut hw, 3 * FRAME_CYCLES);
        assert_eq!(hw.peek::<u16>(SOUNDCNT_X) & 0xF, 0, "length expired");
    }

    /// The sweep clocks at 128 Hz (frame-sequencer steps 2 and 6); the first is the third tick,
    /// where `0x400 + 0x400>>1 = 0x600` shortens the sample clock's reload.
    #[test]
    fn the_sweep_changes_channel_1s_frequency() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.poke(SOUNDCNT_X, ENABLE);
        hw.poke(SOUND1CNT_L, 1u16 << 4 | 1); // shift 1, time 1, increase
        hw.poke(SOUND1CNT_X, TRIGGER | 0x400);
        let before = hw.state.apu.clocks.square(0).reload();

        run_to(&mut hw, 2 * FRAME_CYCLES);
        assert_eq!(hw.state.apu.clocks.square(0).reload(), before, "not yet");
        run_to(&mut hw, 3 * FRAME_CYCLES);
        assert_eq!(hw.state.apu.clocks.square(0).reload(), 16 * (2048 - 0x600), "swept up");
    }

    /// A sweep that leaves the frequency range stops the channel.
    #[test]
    fn a_sweep_overflow_stops_the_channel() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.poke(SOUNDCNT_X, ENABLE);
        hw.poke(SOUND1CNT_L, 1u16 << 4 | 1); // shift 1, time 1, increase
        hw.poke(SOUND1CNT_X, TRIGGER | 0x700); // 0x700 + 0x380 = 0xA80
        assert_eq!(hw.peek::<u16>(SOUNDCNT_X) & 0xF, 0b0001);
        run_to(&mut hw, 3 * FRAME_CYCLES);
        assert_eq!(hw.peek::<u16>(SOUNDCNT_X) & 0xF, 0, "swept out of range");
    }

    /// A trigger lights a channel's status bit; the master enable clearing puts them all out.
    #[test]
    fn the_status_bits_report_the_playing_channels() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.poke(SOUNDCNT_X, ENABLE);
        hw.poke(SOUND3CNT_L, 1u16 << 7);
        for offset in [SOUND1CNT_X, SOUND3CNT_X] {
            hw.poke(offset, TRIGGER);
        }
        for offset in [IO + 0x06C, SOUND4CNT_H] {
            hw.poke(offset, TRIGGER);
        }
        assert_eq!(hw.peek::<u16>(SOUNDCNT_X) & 0xF, 0b1111, "all four on");
        hw.poke(SOUNDCNT_X, 0u16);
        assert_eq!(hw.peek::<u16>(SOUNDCNT_X) & 0xF, 0, "disabled");
    }

    /// The sample event is gated by the master enable: none at power-on, one after it starts.
    #[test]
    fn the_sample_event_waits_for_the_master_enable() {
        let mut hw = Hardware::new(Timing::Scheduling);
        // Sound is off, so the earliest event is still the PPU's HBlankStart.
        assert_eq!(hw.state.scheduler.next_due(), Some(960));
        hw.poke(SOUNDCNT_X, ENABLE);
        assert_eq!(hw.state.scheduler.next_due(), Some(512), "the first (default 9-bit) sample");
    }

    /// The sample event's period is `SOUNDBIAS`'s resolution: 6-bit means every 64 cycles.
    #[test]
    fn the_sample_event_follows_soundbias() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.enable_timeline(TimelineCapacity::all(1 << 16));
        hw.poke(SOUNDBIAS, 3u16 << 14); // 6-bit: 64 cycles
        hw.poke(SOUNDCNT_X, ENABLE);
        run_to(&mut hw, 4 * 64);
        let samples: Vec<u64> = hw
            .timeline()
            .iter()
            .filter(|entry| matches!(entry.kind, TimelineKind::Event(Event::Apu(ApuEvent::Sample))))
            .map(|entry| entry.time)
            .collect();
        assert_eq!(samples, [64, 128, 192, 256]);
    }

    /// The sample event now mixes: with a channel on, the output leaves the bias.
    #[test]
    fn the_sample_event_mixes_a_channel() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.poke(SOUNDCNT_X, ENABLE);
        hw.poke(SOUND1CNT_H, 15u16 << 12 | 2 << 6); // volume 15, 50% duty, no envelope step
        hw.poke(SOUND1CNT_X, TRIGGER | 0x7FF); // trigger, the fastest square steps
        hw.poke(SOUNDCNT_L, 0xFF77u16); // both master volumes 7, all channels enabled
        run_to(&mut hw, 512); // one sample
        let sample = hw.state.apu.last_sample;
        assert_ne!(sample.left, 0x200, "a channel is mixed in");
        assert_eq!(sample.left, sample.right, "both sides");
    }

    /// A stem (`set_solo`) renders only the chosen source into `last_sample`.
    #[test]
    fn a_solo_isolates_a_source() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.poke(SOUNDCNT_X, ENABLE);
        hw.poke(SOUND1CNT_H, 15u16 << 12 | 2 << 6);
        hw.poke(SOUND1CNT_X, TRIGGER | 0x7FF);
        hw.poke(SOUNDCNT_L, 0xFF77u16);
        run_to(&mut hw, 512);
        assert_ne!(hw.state.apu.last_sample.left, 0x200, "channel 1 is mixed in");

        // Solo the empty FIFO: the mix is silence (the bias) again.
        hw.state.apu.set_solo(Some(crate::audio::Source::Fifo(0)));
        run_to(&mut hw, 1024);
        assert_eq!(hw.state.apu.last_sample.left, 0x200, "soloing a silent source leaves silence");

        // And back to the full mix.
        hw.state.apu.set_solo(None);
        run_to(&mut hw, 1536);
        assert_ne!(hw.state.apu.last_sample.left, 0x200, "the mix is back");
    }

    /// A timer overflow reaches the APU: the FIFO it clocks moves a byte.
    #[test]
    fn a_timer_overflow_clocks_the_fifo_through_hardware() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.poke::<u8>(FIFO_A_L, 0x12); // one byte queued
        hw.poke(SOUNDCNT_H, 0x0304u16); // A: 100%, right+left, timer 0
        hw.poke(SOUNDCNT_X, ENABLE);
        hw.poke(TM0CNT_L, 0xFFF0u16); // reload: overflow after 16 cycles
        hw.poke(TM0CNT_H, 0x0080u16); // start, prescaler F/1
        run_to(&mut hw, 16);
        assert_eq!(hw.state.apu.fifo_samples[0], 0x12, "the timer's overflow clocked FIFO A");
    }

    /// A Direct Sound FIFO feeds the mix: +0x40 at full volume, weighted ×4, lands on the bias.
    #[test]
    fn the_sample_event_mixes_a_fifo() {
        let mut hw = Hardware::new(Timing::Scheduling);
        hw.poke::<u8>(FIFO_A_L, 0x40);
        hw.poke(SOUNDCNT_H, 0x0304u16); // A: 100%, right+left, timer 0
        hw.poke(SOUNDCNT_X, ENABLE);
        hw.poke(TM0CNT_L, 0xFFF0u16);
        hw.poke(TM0CNT_H, 0x0080u16);
        run_to(&mut hw, 512); // the timer overflow, then a sample
        assert_eq!(hw.state.apu.last_sample.left, 0x200 + 0x100, "the FIFO's ×4 share");
        assert_eq!(hw.state.apu.last_sample.right, 0x200 + 0x100, "both sides");
    }

    /// The full refill path: a timer overflow clocks the (empty, half-empty) FIFO A, which asks
    /// DMA1 for 16 bytes, and DMA1's 4-word burst delivers them.
    #[test]
    fn a_fifo_underrun_pulls_a_dma_refill() {
        let mut hw = Hardware::new(Timing::Scheduling);
        for i in 0..16u32 {
            hw.poke(IWRAM + i, i as u8);
        }
        // DMA1: IWRAM -> FIFO_A, Special + Repeat + enable.
        hw.poke(DMA1_SAD, 0x0000u16);
        hw.poke(DMA1_SAD + 2, 0x0300u16); // 0x0300_0000
        hw.poke(DMA1_DAD, 0x00A0u16);
        hw.poke(DMA1_DAD + 2, 0x0400u16); // 0x0400_00A0
        hw.poke(DMA1_CNT_H, (1u16 << 9) | (3 << 12) | (1 << 15));
        // FIFO A on timer 0, enabled, at 100%.
        hw.poke(SOUNDCNT_H, 0x0304u16);
        hw.poke(SOUNDCNT_X, ENABLE);
        // Timer 0 overflows once, at 0x8000, clocking the empty FIFO: it asks DMA1.
        hw.poke(TM0CNT_L, 0x8000u16);
        hw.poke(TM0CNT_H, 0x0080u16);
        run_to(&mut hw, 0x8000);
        assert_eq!(hw.state.apu.fifo_a.len, 0, "empty, so it asked");

        for _ in 0..4 {
            hw.dma_step();
        }
        assert_eq!(hw.state.apu.fifo_a.len, 16, "DMA1's burst refilled it");
    }

    /// The scheduler equivalence check: the two modes handle the same `(time, event)` stream
    /// (every frame-sequencer tick at the same time), and the channels, lengths and sweep agree.
    #[test]
    fn both_modes_handle_the_same_events() {
        let mut scheduling = Hardware::new(Timing::Scheduling);
        let mut polling = Hardware::new(Timing::Polling);
        for hw in [&mut scheduling, &mut polling] {
            hw.enable_timeline(TimelineCapacity::all(1 << 16));
            channels(hw);
        }
        for t in sync_times(0x5EED_A1CE, 10) {
            run_to(&mut scheduling, t);
            run_to(&mut polling, t);
            assert_eq!(scheduling.state.apu.ch1, polling.state.apu.ch1, "channel 1, t = {t}");
            assert_eq!(scheduling.state.apu.ch4, polling.state.apu.ch4, "channel 4, t = {t}");
            assert_eq!(scheduling.state.apu.sequencer, polling.state.apu.sequencer, "sequencer, t = {t}");
            assert_eq!(scheduling.state.apu.playing, polling.state.apu.playing, "playing, t = {t}");
            assert_eq!(scheduling.state.apu.lengths, polling.state.apu.lengths, "lengths, t = {t}");
            assert_eq!(scheduling.state.apu.sweep, polling.state.apu.sweep, "sweep, t = {t}");
            assert_eq!(scheduling.state.apu.psg_levels, polling.state.apu.psg_levels, "levels, t = {t}");
            assert_eq!(scheduling.state.apu.last_sample, polling.state.apu.last_sample, "sample, t = {t}");
        }
        let (scheduling, polling) = (scheduling.timeline(), polling.timeline());
        let first_difference = scheduling.iter().zip(&polling).position(|(a, b)| a != b);
        assert_eq!(first_difference, None, "first differing event");
        assert_eq!(scheduling.len(), polling.len());
        let ticks = scheduling.iter().filter(|entry| matches!(entry.kind, TimelineKind::Event(Event::Apu(_)))).count();
        assert!(ticks > 50, "covers many frame-sequencer ticks: {ticks}");
    }
}
