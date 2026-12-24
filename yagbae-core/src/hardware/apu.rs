//! The APU (sound): the sound registers' storage and their read/write mechanics.
//! Values from GBATEK ("GBA Sound").
//!
//! Offsets, halfword-aligned as the dispatch delivers them:
//!   `0x060`–`0x08E`  the control registers (the odd gaps are unused)
//!   `0x090`–`0x09E`  Wave RAM; two 32-digit (4-bit) banks and the playback rotation
//!                    (`wave.rs`), reached through this window
//!   `0x0A0`–`0x0A6`  FIFO A and B (write-only)
//!
//! While the master enable (`SOUNDCNT_X` bit 7) is clear, the PSG registers `0x060`-`0x081` are
//! gated: reads return 0 and writes (and their side effects) are ignored. Clearing the enable
//! also resets them. `SOUNDCNT_H`, `SOUNDCNT_X`, `SOUNDBIAS`, Wave RAM and the FIFOs are not
//! gated.

use super::clocked::{Clocked, Signals, Timing};
use super::dma::Dma;
use super::io::ByteMask;
use super::scheduler::Scheduler;
use crate::audio::Source;
use crate::field::Field;
use crate::state::{ApuState, ChannelState, FifoState};

mod envelope;
mod frame_sequencer;
mod length;
mod level;
mod mixer;
mod noise;
mod sample_clocks;
mod square;
mod sweep;
mod wave;
use frame_sequencer::{FRAME_CYCLES, SoundFrameSequencer};
use length::Length;
use noise::Noise;
use sample_clocks::SampleClocks;
use square::Square;
use sweep::Sweep;
use wave::{WaveMode, WaveRam};

/// The APU's IO range, halfword offsets: `SOUND1CNT_L` through `FIFO_B_H`.
pub const APU_FIRST: u32 = 0x060;
pub const APU_LAST: u32 = 0x0A6;

/// The control registers: `SOUND1CNT_L` through the unused halfword after `SOUNDBIAS`.
const CONTROL_FIRST: u32 = 0x060;
const CONTROL_LAST: u32 = 0x08E;
/// Wave RAM: two banks of 32 4-bit digits, 16 bytes.
const WAVE_FIRST: u32 = 0x090;
const WAVE_LAST: u32 = 0x09E;
/// FIFO A and B: each 4 bytes, two halfwords.
const FIFO_FIRST: u32 = 0x0A0;
const FIFO_LAST: u32 = 0x0A6;

const HALFWORD: u32 = size_of::<u16>() as u32;

/// How many halfwords each block holds.
const CONTROL_HALFWORDS: usize = ((CONTROL_LAST - CONTROL_FIRST) / HALFWORD + 1) as usize;
const WAVE_HALFWORDS: usize = ((WAVE_LAST - WAVE_FIRST) / HALFWORD + 1) as usize;

const _: () = assert!(APU_FIRST == CONTROL_FIRST);
const _: () = assert!(CONTROL_LAST + HALFWORD == WAVE_FIRST);
const _: () = assert!(WAVE_LAST + HALFWORD == FIFO_FIRST);
const _: () = assert!(FIFO_LAST == APU_LAST);
const _: () = assert!(CONTROL_HALFWORDS == 24 && WAVE_HALFWORDS == 8);

/// The index in `stored` of a control register, from its IO offset.
const fn control_at(offset: u32) -> usize {
    ((offset - CONTROL_FIRST) / HALFWORD) as usize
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
const SOUNDCNT_L: u32 = 0x080;
const SOUNDCNT_H: u32 = 0x082;
const SOUNDCNT_X: u32 = 0x084;
const SOUNDBIAS: u32 = 0x088;

const SOUND1CNT_L_AT: usize = control_at(SOUND1CNT_L);
const SOUND1CNT_H_AT: usize = control_at(SOUND1CNT_H);
const SOUND1CNT_X_AT: usize = control_at(SOUND1CNT_X);
const SOUND2CNT_L_AT: usize = control_at(SOUND2CNT_L);
const SOUND2CNT_H_AT: usize = control_at(SOUND2CNT_H);
const SOUND3CNT_L_AT: usize = control_at(SOUND3CNT_L);
const SOUND3CNT_H_AT: usize = control_at(SOUND3CNT_H);
const SOUND3CNT_X_AT: usize = control_at(SOUND3CNT_X);
const SOUND4CNT_L_AT: usize = control_at(SOUND4CNT_L);
const SOUND4CNT_H_AT: usize = control_at(SOUND4CNT_H);
const SOUNDCNT_L_AT: usize = control_at(SOUNDCNT_L);
const SOUNDCNT_H_AT: usize = control_at(SOUNDCNT_H);
const SOUNDCNT_X_AT: usize = control_at(SOUNDCNT_X);
const SOUNDBIAS_AT: usize = control_at(SOUNDBIAS);

/// `SOUNDCNT_X` bit 7: the PSG/FIFO master enable.
const MASTER_ENABLE: Field<u16> = Field::bit(7);
/// `SOUND3CNT_L` bit 5: two Wave RAM banks (64 digits) rather than one (32).
const WAVE_DIMENSION: Field<u16> = Field::bit(5);
/// `SOUND3CNT_L` bit 6: the Wave RAM bank that plays (and that playback starts on).
const WAVE_BANK: Field<u16> = Field::bit(6);
/// `SOUNDCNT_H` bit 11 / bit 15: writing 1 resets FIFO A / B.
const FIFO_A_RESET: Field<u16> = Field::bit(11);
const FIFO_B_RESET: Field<u16> = Field::bit(15);
/// A channel control register's bit 15: writing 1 (re)starts the channel.
const TRIGGER: Field<u16> = Field::bit(15);
/// `SOUNDxCNT_X` / `SOUNDxCNT_H` bits 0-10: a channel's frequency, which the sweep updates.
const FREQUENCY: Field<u16> = Field::new(0, 11);
/// `SOUND3CNT_L` bit 7: channel 3 playback (0 = stop).
const CH3_PLAY: Field<u16> = Field::bit(7);
/// `SOUND4CNT_H` bit 3: the noise counter is 7 bits (rather than 15).
const WIDTH_7: Field<u16> = Field::bit(3);
/// `SOUND1CNT_H` / `SOUND2CNT_L` bits 6-7: a square channel's duty pattern.
const DUTY: Field<u16> = Field::new(6, 2);
/// `SOUND3CNT_H` bits 13–14 / bit 15: the wave channel's volume, or 75% forced.
const WAVE_VOLUME: Field<u16> = Field::new(13, 2);
const WAVE_FORCE: Field<u16> = Field::bit(15);
/// `SOUNDCNT_H` bits 2 and 3: the DMA A / B volume (100% when set).
const FIFO_VOLUME: [Field<u16>; 2] = [Field::bit(2), Field::bit(3)];
/// `SOUNDCNT_H` bits 10 and 14: the timer (0 or 1) that clocks FIFO A / B.
const FIFO_TIMER: [Field<u16>; 2] = [Field::bit(10), Field::bit(14)];
/// `SOUNDCNT_L` bits 0-2 / 4-6: the PSG channels' master volume, right / left.
const MASTER_VOLUME: [Field<u16>; 2] = [Field::new(0, 3), Field::new(4, 3)];
/// `SOUNDCNT_L` bits 8-11 / 12-15: the PSG channels' right / left enables (channel 1 = bit 0).
const PSG_ENABLED: [Field<u16>; 2] = [Field::new(8, 4), Field::new(12, 4)];
/// `SOUNDCNT_H` bits 0-1: the PSG channels' volume (0=25%, 1=50%, 2=100%).
const PSG_VOLUME: Field<u16> = Field::new(0, 2);
/// `SOUNDCNT_H` bits 8 and 12 / 9 and 13: the FIFO A / B enables, right / left (A = index 0).
const FIFO_RIGHT: [Field<u16>; 2] = [Field::bit(8), Field::bit(12)];
const FIFO_LEFT: [Field<u16>; 2] = [Field::bit(9), Field::bit(13)];

/// `SOUNDBIAS`'s reset value (GBATEK): bias field 0x100 (a DAC bias of 0x200), PWM rate 0
/// (9-bit, 32.768 kHz).
const SOUNDBIAS_DEFAULT: u16 = 0x0200;
/// `SOUNDBIAS` bits 14-15: the amplitude resolution / sampling cycle (9, 8, 7 or 6 bits).
const SOUNDBIAS_RESOLUTION: Field<u16> = Field::new(14, 2);
/// `SOUNDBIAS` bits 1-9: the DAC's bias, the level silence sits at, in units of 2 (the DAC is
/// 10-bit). The reset's 0x100 is a bias of 0x200 — the output's midpoint.
const SOUNDBIAS_BIAS: Field<u16> = Field::new(1, 9);

/// A Direct Sound FIFO's capacity: 8 x 32-bit words (32 bytes, GBATEK).
const FIFO_BYTES: usize = 32;
/// The fill at or below which a FIFO asks DMA for a refill (GBATEK: 4 x 32 bits, 16 bytes).
const FIFO_HALF: usize = 16;

/// How one control halfword behaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Register {
    /// The bits a write changes; the rest keep their old value.
    writable: u16,
    /// The bits a read returns from `stored`; the rest read 0. (`SOUNDCNT_X`'s channel status
    /// bits are ORed in by `read` from the engine, not stored.)
    readable: u16,
}

/// Nothing there: writes dropped, reads 0.
const UNUSED: Register = Register { writable: 0, readable: 0 };

/// Every control halfword from `CONTROL_FIRST`, in address order. `writable` keeps the fields a
/// device reads back later (a length, a frequency); `readable` is what a program sees.
const LAYOUT: [Register; CONTROL_HALFWORDS] = [
    Register { writable: 0x007F, readable: 0x007F }, // 0x060 SOUND1CNT_L: sweep
    Register { writable: 0xFFFF, readable: 0xFFC0 }, // 0x062 SOUND1CNT_H: duty/envelope, length (w)
    Register { writable: 0x47FF, readable: 0x4000 }, // 0x064 SOUND1CNT_X: frequency (w), length flag
    UNUSED,                                          // 0x066
    Register { writable: 0xFFFF, readable: 0xFFC0 }, // 0x068 SOUND2CNT_L
    UNUSED,                                          // 0x06A
    Register { writable: 0x47FF, readable: 0x4000 }, // 0x06C SOUND2CNT_H
    UNUSED,                                          // 0x06E
    Register { writable: 0x00E0, readable: 0x00E0 }, // 0x070 SOUND3CNT_L: dimension/bank/on
    Register { writable: 0xE0FF, readable: 0xE000 }, // 0x072 SOUND3CNT_H: volume, length (w)
    Register { writable: 0x47FF, readable: 0x4000 }, // 0x074 SOUND3CNT_X
    UNUSED,                                          // 0x076
    Register { writable: 0xFF3F, readable: 0xFF00 }, // 0x078 SOUND4CNT_L: envelope, length (w)
    UNUSED,                                          // 0x07A
    Register { writable: 0x40FF, readable: 0x40FF }, // 0x07C SOUND4CNT_H: ratio/width/shift
    UNUSED,                                          // 0x07E
    Register { writable: 0xFF77, readable: 0xFF77 }, // 0x080 SOUNDCNT_L
    Register { writable: 0x770F, readable: 0x770F }, // 0x082 SOUNDCNT_H
    Register { writable: 0x0080, readable: 0x008F }, // 0x084 SOUNDCNT_X: enable, status bits
    UNUSED,                                          // 0x086
    Register { writable: 0xC3FE, readable: 0xC3FE }, // 0x088 SOUNDBIAS
    UNUSED,                                          // 0x08A
    UNUSED,                                          // 0x08C
    UNUSED,                                          // 0x08E
];

/// The control halfword at IO `offset`: its index in `stored` and its behaviour.
fn register(offset: u32) -> (usize, Register) {
    debug_assert!((CONTROL_FIRST..=CONTROL_LAST).contains(&offset), "no APU register at IO offset {offset:#x}");
    let index = control_at(offset);
    (index, LAYOUT[index])
}

/// Whether the halfword at IO `offset` drives a read: Wave RAM, and the control halfwords that
/// exist; the FIFOs are write-only and the gaps are unused (`bus.md`, the IO decoder).
pub(super) fn readable(offset: u32) -> bool {
    match offset {
        WAVE_FIRST..=WAVE_LAST => true,
        FIFO_FIRST..=FIFO_LAST => false,
        CONTROL_FIRST..=CONTROL_LAST => register(offset).1.readable != 0,
        _ => false,
    }
}

/// One Direct Sound FIFO: a ring of queued bytes, oldest replayed first. A program pushes to
/// it through `FIFO_A` / `FIFO_B`; a timer overflow pops one to the sound circuit and asks DMA
/// for a refill when half-empty (`timer_overflow`).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
struct Fifo {
    data: [u8; FIFO_BYTES],
    /// Where the next byte goes.
    write: usize,
    /// How many bytes are queued (`read` is `write - len`, modulo `FIFO_BYTES`).
    len: usize,
}

impl Default for Fifo {
    fn default() -> Fifo {
        Fifo { data: [0; FIFO_BYTES], write: 0, len: 0 }
    }
}

impl Fifo {
    /// Queue `byte`; a full FIFO drops it.
    fn push(&mut self, byte: u8) {
        if self.len == FIFO_BYTES {
            return;
        }
        self.data[self.write] = byte;
        self.write = (self.write + 1) % FIFO_BYTES;
        self.len += 1;
    }

    /// The oldest queued byte, or `None` when empty. A timer overflow drains one to the sound
    /// circuit.
    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let read = (self.write + FIFO_BYTES - self.len) % FIFO_BYTES;
        self.len -= 1;
        Some(self.data[read])
    }

    /// Forget everything queued (a `SOUNDCNT_H` FIFO reset).
    fn clear(&mut self) {
        self.write = 0;
        self.len = 0;
    }

    /// The level this step: the next sample at `gain` (`level::fifo_gain`); silence when empty.
    #[allow(dead_code)]
    fn level(&mut self, gain: level::Gain) -> level::Level {
        self.pop().map_or(0, |sample| level::fifo_level(sample, gain))
    }
}

/// The sound registers. `stored` is every control halfword as written (its writable bits),
/// readable or not; the four channels' waveform state is `ch1`–`ch4`; the FIFOs' contents are
/// `fifo_a` / `fifo_b`.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Apu {
    stored: [u16; CONTROL_HALFWORDS],
    /// Channels 1 and 2: square (`square.rs`).
    ch1: Square,
    ch2: Square,
    /// Channel 3: Wave RAM, the two banks and the playback rotation (`wave.rs`).
    ch3: WaveRam,
    /// Channel 4: noise, the polynomial counter (`noise.rs`).
    ch4: Noise,
    /// The sample clocks: when each channel steps (`sample_clocks.rs`).
    clocks: SampleClocks,
    fifo_a: Fifo,
    fifo_b: Fifo,
    /// The frame sequencer's step (`frame_sequencer.rs`).
    #[serde(default)]
    sequencer: SoundFrameSequencer,
    /// The four channels' length counters, clocked at 256 Hz (`length.rs`).
    #[serde(default)]
    lengths: [Length; 4],
    /// Whether each channel is on (its `SOUNDCNT_X` status bit). A trigger sets it; length
    /// expiry, a sweep overflow, or the master enable clears it.
    #[serde(default)]
    playing: [bool; 4],
    /// Channel 1's frequency sweep (`sweep.rs`).
    #[serde(default)]
    sweep: Sweep,
    /// Polling mode: cycles counted towards the next frame-sequencer tick.
    #[serde(default)]
    frame_count: u32,
    /// The scheduler's timing mode: a register write that changes the sample event (the master
    /// enable) schedules it only when scheduling, so polling keeps its own count.
    #[serde(default)]
    timing: Timing,
    /// Polling mode: cycles counted towards the next sample event.
    #[serde(default)]
    sample_count: u32,
    /// The due time of the last sample: a sample advances the channel clocks by the cycles
    /// since it (using the event's due time, so late handling doesn't drift).
    #[serde(default)]
    sample_at: u64,
    /// The last level each PSG channel produced, reused when its clock didn't fire this sample.
    #[serde(default)]
    psg_levels: [level::Level; 4],
    /// The last mixed sample: the start of the host-output path.
    #[serde(default)]
    last_sample: mixer::Sample,
    /// A debug *stem* (`audio::Source`): render only this source into `last_sample`. A host-side
    /// render, not the machine's, so it's skipped by save states.
    #[serde(skip)]
    solo: Option<Source>,
    /// The byte each FIFO is replaying: moved from its queue on a timer overflow, with the last
    /// one repeating when the queue empties (GBATEK's sound DMA procedure).
    #[serde(default)]
    fifo_samples: [u8; 2],
}

impl Default for Apu {
    fn default() -> Apu {
        let mut stored = [0; CONTROL_HALFWORDS];
        stored[SOUNDBIAS_AT] = SOUNDBIAS_DEFAULT;
        Apu {
            stored,
            ch1: Square::default(),
            ch2: Square::default(),
            ch3: WaveRam::default(),
            ch4: Noise::default(),
            clocks: SampleClocks::default(),
            fifo_a: Fifo::default(),
            fifo_b: Fifo::default(),
            sequencer: SoundFrameSequencer::default(),
            lengths: [Length::default(); 4],
            playing: [false; 4],
            sweep: Sweep::default(),
            frame_count: 0,
            timing: Timing::default(),
            sample_count: 0,
            sample_at: 0,
            psg_levels: [0; 4],
            last_sample: mixer::Sample::default(),
            solo: None,
            fifo_samples: [0; 2],
        }
    }
}

impl Apu {
    /// An APU whose register writes know the scheduler's timing mode.
    pub fn new(timing: Timing) -> Apu {
        Apu { timing, ..Apu::default() }
    }

    /// `SOUND3CNT_L`'s Wave RAM fields and the master enable, as `WaveRam` takes them.
    fn wave_mode(&self) -> WaveMode {
        let control = self.stored[SOUND3CNT_L_AT];
        WaveMode {
            enabled: MASTER_ENABLE.flag(self.stored[SOUNDCNT_X_AT]),
            two_banks: WAVE_DIMENSION.flag(control),
            play_bank: WAVE_BANK.flag(control) as usize,
        }
    }

    /// The wave channel's volume, as `level::wave_gain` takes it.
    #[allow(dead_code)]
    fn wave_gain(&self) -> level::Gain {
        let control = self.stored[SOUND3CNT_H_AT];
        level::wave_gain(WAVE_VOLUME.get(control) as u8, WAVE_FORCE.flag(control))
    }

    /// A Direct Sound FIFO's volume, as `level::fifo_gain` takes it.
    fn fifo_gain(&self, channel: usize) -> level::Gain {
        level::fifo_gain(FIFO_VOLUME[channel].flag(self.stored[SOUNDCNT_H_AT]))
    }

    /// The mixer's per-side settings, from `SOUNDCNT_L` and `SOUNDCNT_H`
    #[allow(dead_code)]
    fn mixer(&self) -> mixer::Control {
        let l = self.stored[SOUNDCNT_L_AT];
        let h = self.stored[SOUNDCNT_H_AT];
        let psg_volume = level::psg_volume_gain(PSG_VOLUME.get(h) as u8);
        let output = |master: Field<u16>, enabled: Field<u16>, fifo: [Field<u16>; 2]| mixer::OutputMix {
            psg: level::master_gain(master.get(l) as u8).then(psg_volume),
            psg_enabled: enabled.get(l) as u8,
            fifo_enabled: fifo[0].flag(h) as u8 | (fifo[1].flag(h) as u8) << 1,
        };
        mixer::Control {
            right: output(MASTER_VOLUME[0], PSG_ENABLED[0], FIFO_RIGHT),
            left: output(MASTER_VOLUME[1], PSG_ENABLED[1], FIFO_LEFT),
            bias: self.audio_bias() as i32,
            bits: 9 - SOUNDBIAS_RESOLUTION.get(self.stored[SOUNDBIAS_AT]) as u8,
        }
    }

    /// Render only `source` into the host output — a *stem* — or the full mix (`None`).
    pub(crate) fn set_solo(&mut self, source: Option<Source>) {
        self.solo = source;
    }

    /// The sound chip's snapshot, for a debugger's `device apu` (see `state`): the control
    /// registers, the master enable, the DAC's rate and bias, and each channel and FIFO.
    pub(crate) fn state(&self) -> ApuState {
        let h = self.stored[SOUNDCNT_H_AT];
        let reloads = [self.clocks.square(0).reload(), self.clocks.square(1).reload(), self.clocks.wave().reload(), self.clocks.noise().reload()];
        let channel = |index: usize, frequency: u16, settings: u16, volume: u8| ChannelState {
            frequency,
            settings,
            playing: self.playing[index],
            volume,
            reload: reloads[index],
            length: self.lengths[index].counter(),
        };
        ApuState {
            soundcnt_l: self.stored[SOUNDCNT_L_AT],
            soundcnt_h: h,
            soundcnt_x: self.stored[SOUNDCNT_X_AT],
            soundbias: self.stored[SOUNDBIAS_AT],
            enabled: self.enabled(),
            rate: self.audio_rate(),
            bias: self.audio_bias(),
            bits: 9 - SOUNDBIAS_RESOLUTION.get(self.stored[SOUNDBIAS_AT]) as u8,
            channels: [
                channel(0, self.stored[SOUND1CNT_X_AT], self.stored[SOUND1CNT_H_AT], self.ch1.volume()),
                channel(1, self.stored[SOUND2CNT_H_AT], self.stored[SOUND2CNT_L_AT], self.ch2.volume()),
                channel(2, self.stored[SOUND3CNT_X_AT], self.stored[SOUND3CNT_H_AT], WAVE_VOLUME.get(self.stored[SOUND3CNT_H_AT]) as u8),
                channel(3, self.stored[SOUND4CNT_H_AT], self.stored[SOUND4CNT_L_AT], self.ch4.volume()),
            ],
            fifos: [
                FifoState { timer: FIFO_TIMER[0].get(h) as u8, full_volume: FIFO_VOLUME[0].flag(h), replay: self.fifo_samples[0], queued: self.fifo_a.len },
                FifoState { timer: FIFO_TIMER[1].get(h) as u8, full_volume: FIFO_VOLUME[1].flag(h), replay: self.fifo_samples[1], queued: self.fifo_b.len },
            ],
        }
    }

    /// `SOUNDCNT_X` bits 0-3: which channels are on (the reading status).
    fn status(&self) -> u16 {
        self.playing.iter().enumerate().fold(0, |bits, (channel, &on)| bits | (on as u16) << channel)
    }

    /// One 128 Hz sweep tick on channel 1: a new frequency updates `SOUND1CNT_X` and the
    /// sample clock; an overflow stops the channel.
    fn sweep_tick(&mut self) {
        match self.sweep.step() {
            sweep::Effect::None => {}
            sweep::Effect::Disable => self.playing[0] = false,
            sweep::Effect::Frequency(frequency) => {
                let mut control = self.stored[SOUND1CNT_X_AT];
                FREQUENCY.set(&mut control, frequency);
                self.stored[SOUND1CNT_X_AT] = control;
                self.clocks.set_square(0, control);
            }
        }
    }

    /// The register at `offset`. Write-only FIFOs and unused halfwords read 0.
    pub fn read(&self, offset: u32) -> u16 {
        match offset {
            WAVE_FIRST..=WAVE_LAST => self.ch3.read(offset, self.wave_mode()),
            FIFO_FIRST..=FIFO_LAST => 0,
            CONTROL_FIRST..=CONTROL_LAST => {
                // While sound is off, the PSG registers (`0x060`-`0x081`, through `SOUNDCNT_L`)
                // read 0. `SOUNDCNT_H`, `SOUNDCNT_X` and `SOUNDBIAS` are not gated.
                if offset <= SOUNDCNT_L && !self.enabled() {
                    return 0;
                }
                let (index, register) = register(offset);
                let value = self.stored[index] & register.readable;
                // `SOUNDCNT_X`'s channel status bits come from the channels, not a write.
                if offset == SOUNDCNT_X { value | self.status() } else { value }
            }
            _ => unreachable!("no APU register at IO offset {offset:#x}"),
        }
    }

    /// The DAC's sampling cycle: `SOUNDBIAS`'s resolution picks 9, 8, 7 or 6 bits, one sample
    /// every `2^bits` master cycles — 512, 256, 128 or 64, i.e. 32.768 down to 262.144 kHz.
    fn sample_period(&self) -> u32 {
        1 << (9 - SOUNDBIAS_RESOLUTION.get(self.stored[SOUNDBIAS_AT]) as u32)
    }

    /// The DAC's current sampling rate in Hz: `2^24 / sample_period` (32.768, 65.536, 131.072 or
    /// 262.144 kHz). For the host resampler (`audio.rs`).
    pub(crate) fn audio_rate(&self) -> u32 {
        1 << (15 + SOUNDBIAS_RESOLUTION.get(self.stored[SOUNDBIAS_AT]) as u32)
    }

    /// The DAC's current bias (`SOUNDBIAS`), `0x200` at reset: the level silence sits at, for
    /// the host conversion (`audio.rs`).
    pub(crate) fn audio_bias(&self) -> u16 {
        SOUNDBIAS_BIAS.get(self.stored[SOUNDBIAS_AT]) << 1
    }

    /// Whether the master enable is set (`SOUNDCNT_X` bit 7). While clear, the PSG registers
    /// (`0x060`-`0x081`, through `SOUNDCNT_L`) are gated: writes are ignored and reads return 0.
    fn enabled(&self) -> bool {
        MASTER_ENABLE.flag(self.stored[SOUNDCNT_X_AT])
    }

    /// The last sample the mixer produced, for the host queue (`audio.rs`). `sample_tick` sets
    /// it.
    pub(crate) fn last_sample(&self) -> mixer::Sample {
        self.last_sample
    }

    /// The master enable came on: start the sample event (scheduling mode).
    fn start_sample(&mut self, scheduler: &mut Scheduler) {
        self.sample_count = 0;
        self.sample_at = scheduler.now;
        if self.timing == Timing::Scheduling {
            scheduler.schedule(ApuEvent::Sample.into(), scheduler.now + self.sample_period() as u64);
        }
    }

    /// A timer's overflow clocks the FIFOs that select it. Each
    /// moves one byte to the sound circuit.
    ///
    /// *verify*: an empty queue repeats the last byte. GBATEK's sound-DMA procedure covers only
    /// the non-empty case (and the half-empty DMA request); repeating is the modelling choice,
    /// the alternatives being silence or a mute.
    pub fn timer_overflow(&mut self, timer: usize, dma: &mut Dma) {
        for (channel, &fifo_timer) in FIFO_TIMER.iter().enumerate() {
            if fifo_timer.get(self.stored[SOUNDCNT_H_AT]) as usize != timer {
                continue;
            }
            let fifo = if channel == 0 { &mut self.fifo_a } else { &mut self.fifo_b };
            if let Some(byte) = fifo.pop() {
                self.fifo_samples[channel] = byte;
            }
            // Half-empty (16 bytes): ask the FIFO's DMA channel (DMA1 for A, DMA2 for B) for a
            // 4-word refill.
            if fifo.len <= FIFO_HALF {
                dma.request_fifo(channel == 1);
            }
        }
    }

    /// One DAC sample: advance each channel's clock by the cycles since the last sample, take
    /// the levels the channels hold, and mix. The FIFOs are clocked by a timer, not here, so
    /// each mixes the sample `timer_overflow` last popped.
    fn sample_tick(&mut self, at: u64) {
        let elapsed = at.saturating_sub(self.sample_at);
        self.sample_at = at;

        let fires = self.clocks.advance(elapsed);
        let duty1 = DUTY.get(self.stored[SOUND1CNT_H_AT]);
        let duty2 = DUTY.get(self.stored[SOUND2CNT_L_AT]);
        let width7 = WIDTH_7.flag(self.stored[SOUND4CNT_H_AT]);
        let mode = self.wave_mode();
        let wave_gain = self.wave_gain();
        if fires[0] > 0 {
            for _ in 0..fires[0] {
                self.psg_levels[0] = self.ch1.level(duty1);
            }
        }
        if fires[1] > 0 {
            for _ in 0..fires[1] {
                self.psg_levels[1] = self.ch2.level(duty2);
            }
        }
        if fires[2] > 0 {
            for _ in 0..fires[2] {
                self.psg_levels[2] = self.ch3.level(mode, wave_gain);
            }
        }
        if fires[3] > 0 {
            for _ in 0..fires[3] {
                self.psg_levels[3] = self.ch4.level(width7);
            }
        }

        // A stopped channel is silent, whatever its last level was.
        let psg = std::array::from_fn(|channel| if self.playing[channel] { self.psg_levels[channel] } else { 0 });
        let fifo = std::array::from_fn(|channel| level::fifo_level(self.fifo_samples[channel], self.fifo_gain(channel)));
        // A stem: render only the selected source.
        let (psg, fifo) = match self.solo {
            None => (psg, fifo),
            Some(Source::Psg(solo)) => (std::array::from_fn(|i| if i == solo { psg[i] } else { 0 }), [0; 2]),
            Some(Source::Fifo(solo)) => ([0; 4], std::array::from_fn(|i| if i == solo { fifo[i] } else { 0 })),
        };
        self.last_sample = self.mixer().mix(mixer::Sources { psg, fifo });
    }

    /// The master enable went off: stop the sample event.
    fn cancel_sample(&mut self, scheduler: &mut Scheduler) {
        self.sample_count = 0;
        if self.timing == Timing::Scheduling {
            scheduler.cancel(ApuEvent::Sample.into());
        }
    }

    /// Write the register at `offset`: the bytes `mask` selects, of the bits that exist. A
    /// control write can also reschedule the sample event (`SOUNDCNT_X`), so this needs the
    /// scheduler.
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, scheduler: &mut Scheduler) {
        match offset {
            WAVE_FIRST..=WAVE_LAST => {
                let mode = self.wave_mode();
                self.ch3.write(offset, value, mask, mode);
            }
            FIFO_FIRST..=FIFO_LAST => {
                let fifo = if offset < FIFO_FIRST + 2 * HALFWORD { &mut self.fifo_a } else { &mut self.fifo_b };
                // Little-endian: the low byte is Data0, replayed first.
                if mask != ByteMask::High {
                    fifo.push(value as u8);
                }
                if mask != ByteMask::Low {
                    fifo.push((value >> 8) as u8);
                }
            }
            CONTROL_FIRST..=CONTROL_LAST => {
                // While sound is off, writes to the PSG registers (`0x060`-`0x081`, through
                // `SOUNDCNT_L`) are ignored: no store, no side effects.
                if offset <= SOUNDCNT_L && !self.enabled() {
                    return;
                }
                let (index, register) = register(offset);
                let old = self.stored[index];
                self.stored[index] = mask.merge_writable(old, value, register.writable);
                self.side_effects(offset, value, old, scheduler);
            }
            _ => unreachable!("no APU register at IO offset {offset:#x}"),
        }
    }

    /// What a write triggers beyond storing: a channel's frequency writes update its sample
    /// clock and its trigger restarts it (channels 1/2/4 also restart their waveform phase);
    /// the FIFO resets in `SOUNDCNT_H`; the PSG register clear when `SOUNDCNT_X` disables sound.
    fn side_effects(&mut self, offset: u32, value: u16, old: u16, scheduler: &mut Scheduler) {
        match offset {
            SOUND1CNT_X => {
                self.clocks.set_square(0, self.stored[SOUND1CNT_X_AT]);
                if TRIGGER.flag(value) {
                    self.ch1.restart(self.stored[SOUND1CNT_H_AT]);
                    self.clocks.restart_square(0);
                    self.playing[0] = true;
                    self.lengths[0].load(self.stored[SOUND1CNT_H_AT], self.stored[SOUND1CNT_X_AT], 64);
                    self.sweep.restart(FREQUENCY.get(self.stored[SOUND1CNT_X_AT]), self.stored[SOUND1CNT_L_AT]);
                }
            }
            SOUND2CNT_H => {
                self.clocks.set_square(1, self.stored[SOUND2CNT_H_AT]);
                if TRIGGER.flag(value) {
                    self.ch2.restart(self.stored[SOUND2CNT_L_AT]);
                    self.clocks.restart_square(1);
                    self.playing[1] = true;
                    self.lengths[1].load(self.stored[SOUND2CNT_L_AT], self.stored[SOUND2CNT_H_AT], 64);
                }
            }
            // Bit 7 is channel 3's playback enable: clearing it stops the channel.
            SOUND3CNT_L => {
                if !CH3_PLAY.flag(self.stored[SOUND3CNT_L_AT]) {
                    self.playing[2] = false;
                }
            }
            SOUND3CNT_X => {
                self.clocks.set_wave(self.stored[SOUND3CNT_X_AT]);
                if TRIGGER.flag(value) {
                    self.clocks.restart_wave();
                    self.playing[2] = CH3_PLAY.flag(self.stored[SOUND3CNT_L_AT]);
                    self.lengths[2].load(self.stored[SOUND3CNT_H_AT], self.stored[SOUND3CNT_X_AT], 256);
                }
            }
            SOUND4CNT_H => {
                let control = self.stored[SOUND4CNT_H_AT];
                self.clocks.set_noise(control & 7, (control >> 4) & 0xF);
                if TRIGGER.flag(value) {
                    self.ch4.restart(WIDTH_7.flag(control), self.stored[SOUND4CNT_L_AT]);
                    self.clocks.restart_noise();
                    self.playing[3] = true;
                    self.lengths[3].load(self.stored[SOUND4CNT_L_AT], control, 64);
                }
            }
            // Bits 11 and 15 are write-only triggers, so they aren't in the stored mask.
            SOUNDCNT_H => {
                if FIFO_A_RESET.flag(value) {
                    self.fifo_a.clear();
                    self.fifo_samples[0] = 0;
                }
                if FIFO_B_RESET.flag(value) {
                    self.fifo_b.clear();
                    self.fifo_samples[1] = 0;
                }
            }
            SOUNDCNT_X => {
                if MASTER_ENABLE.flag(self.stored[SOUNDCNT_X_AT]) {
                    // 0 -> 1: the master enable starts the DAC's sample event.
                    if !MASTER_ENABLE.flag(old) {
                        self.start_sample(scheduler);
                    }
                } else {
                    // While the master enable is clear the PSG registers reset to zero (GBATEK);
                    // the FIFOs are left alone. The sample event stops too.
                    self.stored[..=SOUNDCNT_L_AT].fill(0);
                    self.stored[SOUNDCNT_H_AT] &= 0xFF00;
                    self.playing = [false; 4];
                    self.cancel_sample(scheduler);
                }
            }
            _ => {}
        }
    }
}

/// The APU's events, declared in the order same-time events run (see `Event`).
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ApuEvent {
    /// The frame sequencer's 512 Hz tick (`frame_sequencer.rs`). First, so its unit clocks run
    /// before a sample at the same cycle.
    FrameSequencer,
    /// The DAC's sampling cycle, paced by `SOUNDBIAS`: it advances the channel clocks and
    /// mixes one output sample (`sample_tick`).
    Sample,
}

impl Clocked for Apu {
    type Event = ApuEvent;

    /// Power-on: seed the first frame-sequencer tick. The frame sequencer runs whether sound is
    /// on or off; the sample event waits for the master enable (`start_sample`).
    fn start(&mut self, scheduler: &mut Scheduler) {
        scheduler.schedule(ApuEvent::FrameSequencer.into(), scheduler.now + FRAME_CYCLES as u64);
    }

    /// One frame-sequencer tick: advance the step and, while sound is enabled, clock each of
    /// the tick's units — length (256 Hz) and envelope (64 Hz) on the active channels, and
    /// channel 1's sweep (128 Hz).
    fn on_event(&mut self, event: ApuEvent, signals: &mut Signals) {
        match event {
            ApuEvent::FrameSequencer => {
                let tick = self.sequencer.tick();
                if !MASTER_ENABLE.flag(self.stored[SOUNDCNT_X_AT]) {
                    return;
                }
                if tick.length {
                    for channel in 0..4 {
                        if self.playing[channel] && self.lengths[channel].step() {
                            self.playing[channel] = false;
                        }
                    }
                }
                if tick.envelope {
                    if self.playing[0] {
                        self.ch1.envelope_step();
                    }
                    if self.playing[1] {
                        self.ch2.envelope_step();
                    }
                    if self.playing[3] {
                        self.ch4.envelope_step();
                    }
                }
                if tick.sweep && self.playing[0] {
                    self.sweep_tick();
                }
            }
            ApuEvent::Sample => self.sample_tick(signals.at),
        }
    }

    fn schedule_next(&mut self, event: ApuEvent, at: u64, scheduler: &mut Scheduler) {
        match event {
            ApuEvent::FrameSequencer => scheduler.schedule(ApuEvent::FrameSequencer.into(), at + FRAME_CYCLES as u64),
            // The sample event runs while the master enable is set; disabling stopped the chain.
            ApuEvent::Sample if MASTER_ENABLE.flag(self.stored[SOUNDCNT_X_AT]) => {
                scheduler.schedule(ApuEvent::Sample.into(), at + self.sample_period() as u64);
            }
            ApuEvent::Sample => {}
        }
    }

    /// Polling mode, once per cycle: the frame sequencer's counter and, while sound is enabled,
    /// the sample event's, both pushed at `now`.
    fn poll(&mut self, scheduler: &mut Scheduler) {
        self.frame_count += 1;
        if self.frame_count == FRAME_CYCLES {
            self.frame_count = 0;
            scheduler.push(ApuEvent::FrameSequencer.into(), scheduler.now);
        }
        if !MASTER_ENABLE.flag(self.stored[SOUNDCNT_X_AT]) {
            self.sample_count = 0;
            return;
        }
        self.sample_count += 1;
        if self.sample_count >= self.sample_period() {
            self.sample_count = 0;
            scheduler.push(ApuEvent::Sample.into(), scheduler.now);
        }
    }
}

#[cfg(test)]
mod tests;
