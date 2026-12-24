# APU (Sound)

The GBA's sound: four PSG channels — two square (one with a sweep), a wave, a noise — and two
Direct Sound FIFOs. This note is the design, not an API: what's built, why it's shaped that
way, and what's next. Hardware facts from GBATEK ("GBA Sound", "GBA Sound Control Registers",
"GBA Memory Map", "GBA Timers").

## The guiding split

A sound channel is two things: a **waveform** (what code it produces next) and a **clock**
(when it produces it).

- The **waveform** is a snowflake. Square, wave, noise and the FIFOs each generate their code
  a different way, and channel 1 adds a sweep on top. There is no useful shared abstraction.
- The **clock** is shared. Every PSG channel is a counter that runs out and reloads; only the
  *reload* (the sample rate) differs. The FIFOs are even more different: nothing clocks them
  internally at all — a timer does.

So the code separates them. `square.rs`, `wave.rs`, `noise.rs` (and the `Fifo`) hold waveform
state and expose a `step` that returns the next raw code; `sample_clocks.rs` decides when
`step` is called. Neither knows the other's details, so the frequency can be wired up later
without touching the generators, and each generator can be tested on its own.

The same split runs through volume. The **envelope** (a shared type, `envelope.rs`) gives the
square and noise volume; the control register gives the wave and FIFO volume; `level.rs`
normalizes all of them to one amplitude scale, so the mixer needs no per-source cleverness.

## The six sources

| Channel | Core | Registers | The snowflake |
|---|---|---|---|
| 1 | square | `0x060`–`0x064` | tone sweep |
| 2 | square | `0x068`, `0x06C` | (channel 1 without the sweep) |
| 3 | wave RAM | `0x070`–`0x074` | two banks, rotating shift register |
| 4 | noise | `0x078`, `0x07C` | polynomial counter (LFSR) |
| A, B | Direct Sound | FIFOs `0x0A0` / `0x0A4`, `SOUNDCNT_H` | 8-bit samples, DMA-fed, timer-clocked |

Control registers: `SOUNDCNT_L` (`0x080`, PSG master volume and per-channel L/R enables),
`SOUNDCNT_H` (`0x082`, Direct Sound volume/enables and the PSG's share of the mix),
`SOUNDCNT_X` (`0x084`, the master enable), `SOUNDBIAS` (`0x088`, the DAC's bias and PWM rate);
Wave RAM is `0x090`–`0x09E`.

Only channel 1 has a sweep and only channels 1, 2 and 4 have an envelope; channel 3 has a
static volume. Channels 1 and 2 are the same code path, and FIFOs A and B are identical. So
there are really three PSG generators and one FIFO generator used twice.

## Register layer: `hardware/apu.rs`

`Apu` owns the registers — a field of `HardwareState`, reached through `Owner::Apu`
(`io.rs`) for `0x060`–`0x0A6`.

### Storing write-only fields

A register halfword is a `Register { writable, readable }`: a write stores the `writable`
bits, a read returns `stored & readable`. This separates "which bits a write changes" from
"which bits a program may see." Most registers are all-readable (`writable == readable`), but
some fields are write-only on the bus while a device needs them later:

- the **frequencies** (`SOUNDxCNT_X` bits 0–10, `SOUND4CNT_H`'s ratio/shift) — the sample
  clocks read them to set a reload, but a program reads 0;
- the **lengths** (`SOUNDxCNT_H`/`_L` bits 0–5, `SOUND3CNT_H` bits 0–7) — the frame sequencer
  will read them.

This was learned from a bug: the sample clocks were reading the frequency from `stored` and
always got 0, because the frequency had never been stored. The fix is the split above, and it's
the general rule for any write-only field a device needs. `LAYOUT` is a flat table — one entry
per halfword, gaps are `UNUSED` — because the block has no shared structure to exploit.

### Side effects

Beyond storing, a write triggers:

- **`SOUNDCNT_X` bit 7 cleared** (the master enable): the PSG registers `0x060`–`0x080` reset
  to zero, and `SOUNDCNT_H`'s low byte is cleared. GBATEK: while the enable is clear the
  registers are reset. The FIFOs are left alone.
- **`SOUNDCNT_H` bits 11 / 15**: reset FIFO A / B. These are write-only triggers, so they
  aren't in the stored mask.
- **Channel triggers** (bit 15 of `SOUNDxCNT_X` / `SOUND4CNT_H`): restart the channel's
  waveform, envelope and clock. What "restart" means is per channel — see below.
- **Frequency writes**: update the matching sample clock's reload (below).

When the master enable is clear GBATEK also says writes to `0x060`–`0x080` are ignored and
reads return 0. That gating is in this layer: while bit 7 is clear a write is dropped (no store,
no side effects) and a read returns 0. `SOUNDCNT_H`, `SOUNDCNT_X` and `SOUNDBIAS` are not gated,
nor Wave RAM or the FIFOs.

`SOUNDBIAS` resets to `0x0200` (GBATEK: the default). The BIOS leaves `SOUNDCNT_H = 0x880E`
and `SOUNDBIAS = 0x0200` (`bios.md`, `BIOS_BOOT_IO`).

## Waveform generators

Each generator is waveform state plus a `step` (or `next_digit` / `pop`) that advances it one
*step* and returns the raw code the channel produces: a bit, a 4-bit digit, or an 8-bit sample.
No volume, no timing. The consumed volume and the trigger live here too, where they belong to
the channel.

### `square.rs` — channels 1 and 2

An 8-step position in one of four duty patterns. The patterns are a table of `bool`s, not hex
bytes:

```rust
const DUTY: [[bool; 8]; 4] = [
    [false, false, false, false, false, false, false, true],  // 12.5%
    [true,  false, false, false, false, false, false, true],  // 25%
    [true,  false, false, false, false, true,  true,  true],  // 50%
    [false, true,  true,  true,  true,  true,  true,  false], // 75%
];
```

The phase is a `*verify*` (GBATEK gives the duty fractions and their shapes, not which of the
8 steps are high), so readability matters: the waveform is editable at a glance, where a hex
byte would hide it. `pattern(duty)` does the register-field-to-row selection (`duty & 3`), and
`restart` returns the position to step 0.

### `wave.rs` — channel 3

Two 16-byte banks of 4-bit digits, with the playback rotation baked into the stored words. The
register is a shift register: each step outputs the 4 low bits and rotates the played range by
one digit — one bank's own four 32-bit words, or all eight as one register in two-bank mode.
`WaveRam` stores the physical (rotated) words, so the CPU's window reads and writes them
directly, with no nibble gather. `WaveMode { enabled, two_banks, play_bank }` comes from
`SOUND3CNT_L` bits 5/6 and `SOUNDCNT_X` bit 7; the CPU's window reaches the bank the played one
isn't (or bank 1 while sound is off), and selecting the played bank changes only which range
rotates.

`*verify*`: the exact digit order and rotation direction. GBATEK says only that the register
shifts and the 4 least-significant bits come out.

### `noise.rs` — channel 4

A right-shifting LFSR: the bit shifted out is the output, and when it is set the feedback mask
is XORed back in. Seeded `0x4000` (15-bit) or `0x40` (7-bit) on start, with masks `0x6000` /
`0x60`; maximal, so the stream repeats after 32767 or 127 steps. The seed is the analogue of
the square's step-0 start (above).

### The `Fifo` — Direct Sound A and B

A 32-byte queue. A write pushes its bytes little-endian; `pop` takes the oldest; `clear` empties
it. Reads are 0 (write-only). The CPU's writes are the third way in, after DMA and an initial
sample. Crucially it has **no clock**: a timer overflow pops a byte, and DMA refills the queue
when it runs low. So the FIFO is a *consumer* of timer events, not a producer with its own
clock, which is why `SampleClocks` holds only the four PSG clocks.

## Envelope: `envelope.rs`

The shared square/noise volume. `Envelope` loads its fields from the control register on
`restart` — step time (bits 8–10, 0 = off), direction (bit 11), initial volume (bits 12–15) —
and `step` moves the volume ±1 when its counter runs out. It's clocked by the frame sequencer
at 64 Hz (deferred), and saturates at 0 or 15 and stops (`*verify*`: the DMG's behaviour).

The envelope is its own type rather than a field of the square/noise channels' generators so
both share one implementation, and so the frame sequencer can step them without knowing the
waveform.

## Sample clocks: `sample_clocks.rs`

The other axis: when each PSG channel's `step` is called. One `Divider` per channel:

```rust
pub struct Divider { reload: u32, count: u32 }
```

- `set_reload(r)` — a frequency write: the count in flight keeps running; the next reset uses
  `r`.
- `restart()` — a channel start/trigger: count down from the reload again.
- `tick() -> bool` — one master cycle; true when the step fired and the divider reloaded.

The reloads are pure functions of the frequency fields, derived from the spec against the
2^24 Hz master clock:

| Channel | Frequency | Step reload (cycles) |
|---|---|---|
| square | `131072/(2048-n)` Hz | `16·(2048-n)` |
| wave | `2097152/(2048-n)` digits/s | `8·(2048-n)` |
| noise | `524288/r/2^(s+1)` Hz | `r·2^(s+6)` (or `2^(s+5)` for `r=0`) |

`SampleClocks` holds the four dividers. `apu.rs` keeps their reloads current on every frequency
write (in `side_effects`) and restarts the right one on a trigger — so the engine never reads a
stale rate. `tick` isn't called yet: that's the driver's seam.

This is the same pattern the timers already use (a counter, a reload, an event on expiry) — a
smaller, self-contained version. It deliberately isn't a `Clocked` device yet; when the APU
becomes a scheduler producer, the APU will be, with these dividers as its internal counters.

## Levels: `level.rs`

Volume is the y axis of the earlier split. Every channel normalizes to **one** amplitude scale,
`±FULL` (`FULL = 0x80`), so a `Level` is just a signed amplitude and the mixer's job becomes
"scale, sum, bias, clip" with no per-source special-casing.

```rust
pub type Level = i32;          // a signed amplitude, ±FULL
pub struct Gain(u32);          // a normalized volume, 0..=GAIN_FULL (256)
```

- **`_gain`** reads the volume and returns a `Gain`, the same units for every channel:
  `psg_gain(volume)` (envelope 0–15), `wave_gain(volume, force75)`, `fifo_gain(volume100)`.
  The two *global* PSG volumes live here too: `master_gain(volume)` (`SOUNDCNT_L`, 0–7 per side)
  and `psg_volume_gain(volume)` (`SOUNDCNT_H`, 25/50/100%), which the mixer composes with
  `Gain::then`.
- **`_level`** normalizes the raw code from its own bit depth and applies the gain:
  `psg_level(high, gain)`, `wave_level(digit, gain)`, `fifo_level(sample, gain)`. The depths
  are named (`PSG_BITS = 1`, `WAVE_BITS = 4`, `FIFO_BITS = 8`) and the full-scale magnitude is
  derived, `full_magnitude(bits) = 2^(bits-1)`.

Design decisions in it:

- **`Gain` and `Level` are distinct types.** A gain is a factor, a level an amplitude; sharing
  a type let one pass for the other. `Gain::scale` (a raw code) and `Gain::scale_level` (a
  normalized `Level`) are the only bridges.
- **Magnitudes are unsigned.** `FULL`, `GAIN_FULL` and `Gain`'s value are magnitudes, so
  `u32`; only `Level` and the raw code are signed. `scale` does the arithmetic in unsigned
  magnitudes and applies the sign last.
- **The raw code is 8-bit, not `i32`.** A code is a bit, a 4-bit digit or an 8-bit sample; typing
  it `i32` had it masquerading as a `Level`.
- **The per-source share of the mix is not here.** GBATEK: a PSG channel spans ±0x80, a FIFO
  ±0x200. That weighting is the *mixer's*, so `level.rs` returns a normalized amplitude and
  `mixer.rs` weights a FIFO ×4. `FULL` is the level unit (it happens to equal a PSG's share, so
  the mixer's PSG weight comes out to 1).

The `_gain`/`_level` functions and the channels' `level`/`volume` methods are
`#[allow(dead_code)]` until the driver and the mixer call them.

## Mixer: `mixer.rs`

The last stage of the y axis: the six channels' levels into the DAC's unsigned 10-bit stereo
sample. It is a pure function (`Control::mix`) with no state, so the driver (below) can call it
at the mix rate.

- **Shares.** A PSG channel's `Level` is already ±`FULL` (0x80) and a FIFO's is the same scale,
  so the mixer weights a FIFO ×4 — GBATEK: a FIFO reaches the full range (±0x200) against a
  PSG's quarter (±0x80). That one per-source difference is one constant (`FIFO_SHARE`).
- **Global volumes.** Each channel's own volume (the envelope, a wave level, a FIFO's 50/100%)
  is already in its `Level`. The mixer applies the two that are global to the PSG: `SOUNDCNT_L`'s
  per-side master volume (0–7) and `SOUNDCNT_H`'s PSG volume (25/50/100%), composed into one
  `Gain` per side (`Gain::then`).
- **Enables.** `SOUNDCNT_L`'s per-side PSG enables and `SOUNDCNT_H`'s per-side FIFO enables
  gate each source on each output. `SOUNDCNT_L` really carries *two* master volumes (bits 0–2
  right, 4–6 left), so `Control` is one `OutputMix` per output. `SOUNDCNT_H`'s FIFO enables are
  interleaved (A right=8, A left=9, B right=12, B left=13), so `apu.rs` gathers them into a bit
  per FIFO.
- **Bias, depth and clip.** Each enabled source is scaled (the global PSG gain on each PSG
  channel, the ×4 share on each FIFO; `scale_level` wants a single channel's ±`FULL` level, so
  scaling happens before summing), the sources are summed, `SOUNDBIAS`'s bias lifts the signed
  mix into the DAC's `0..=0x3FF`, the result is quantized to `SOUNDBIAS`'s **depth** (the
  amplitude resolution: 9/8/7/6 bits, the same field as the sampling cycle), and values outside
  clip (GBATEK: the six together can reach ±0x600). Both the bias and the depth come from
  `SOUNDBIAS`, so `Apu::mixer` puts them in `Control`; `mixer.rs` treats the output as a code on
  a `2^depth` grid (keeping the top bits: a coarser grid over the same range, not a smaller one).

The register bit positions stay in `apu.rs` (`Apu::mixer`), which builds a `mixer::Control`;
`mixer.rs` knows only volumes, enables, the bias, the depth and shares.

*verify*: GBATEK gives the master volume's range (0–7) but not its ratio; `level.rs` reads
0 = mute, 7 = full. It also reads `SOUNDCNT_H`'s PSG volume value 3 ("Prohibited") as 100%.

## Frame sequencer: `frame_sequencer.rs`

The APU's own clock and first scheduler producer: a 512 Hz step counter (one tick every
`2^24 / 512 = 32768` master cycles), an 8-step cycle over which it clocks the length (256 Hz:
steps 0, 2, 4, 6), the sweep (128 Hz: steps 2, 6) and the envelope (64 Hz: step 7).

The APU implements `Clocked` (`apu.rs`): `ApuEvent::FrameSequencer` reschedules itself every
32768 cycles (`schedule_next`), and `poll` counts to 32768. It is seeded from power-on whether
sound is on or off — the PPU's approach to its line clock — and `on_event` consults the master
enable before doing any of the tick's work.

Each tick clocks all three units, gated on the channel's **playing** flag (its `SOUNDCNT_X`
status bit): a trigger sets it, and length expiry, a sweep overflow or the master enable clears
it. `Apu::read` returns the status bits from the flag, not from `stored`.

- **Length** (`length.rs`): a counter, loaded from the channel's length data on trigger (max 64
  for square/noise, 256 for wave) and decremented at 256 Hz. At zero, with the channel's length
  flag set, the channel stops (`playing = false`). *verify*: a trigger reloads only when the
  counter has run out (the DMG's rule; GBATEK doesn't spell out the GBA's).
- **Sweep** (`sweep.rs`): channel 1's frequency, shifted by `frequency >> shift` toward or away
  from zero every `time` ticks at 128 Hz, disabling the channel when it leaves the 11-bit range.
  `Apu::sweep_tick` writes the new frequency back to `SOUND1CNT_X` and the sample clock's reload.
  *verify*: the trigger's immediate overflow check and the "zombie" write behaviour aren't
  modelled, and time 0 reads as off.
- **Envelope** (`envelope.rs`): the square/noise volume, stepped at 64 Hz on playing channels.

Design decisions:

- **The sequencer runs while disabled.** The alternative is to schedule on the `SOUNDCNT_X`
  enable edge and cancel on disable, which needs the scheduler in `Apu::write` (as the timers
  have). Scheduling from power-on keeps the register path unchanged and costs one idle event
  per 512 Hz; the only observable difference is the phase on re-enable (*verify*).
- **The phase is a *verify*.** GBATEK gives the rates, not which step clocks each unit; this
  follows the DMG's step order and clocks the current step, then advances.

## The sample event: `ApuEvent::Sample`

The DAC's sampling cycle: one event every `SOUNDBIAS`'s period, `2^bits` master cycles
(512/256/128/64 for 9/8/7/6 bits, i.e. 32.768–262.144 kHz). It carries the channel catch-up:
each sample advances each channel's `Divider` by the cycles since the last one
(`Divider::advance` — the division, equivalent to that many `tick`s), steps its generator that
many times, and `Control::mix`es the six levels into `last_sample`, the start of the host path.
A channel that isn't playing contributes zero; a channel whose clock didn't fire holds its last
level (`psg_levels`), so a slow channel is constant across many samples. The two Direct Sound
FIFOs join the same mix (below).

*verify*: the level is computed on a step, so an envelope change between steps waits for the
next one instead of taking effect immediately, and a channel stays silent until its first step.

Unlike the frame sequencer it is **register-driven**, the timers' pattern:

- The master enable's 0→1 edge (`SOUNDCNT_X` bit 7) schedules it; 1→0 cancels it. So no APU
  event exists while sound is off, and the machine's event cadence is unchanged unless a game
  is actually playing sound.
- `schedule_next` re-arms at `at + period` while enabled; `poll` counts to the period. The
  period is re-read from `SOUNDBIAS` on each re-arm (*verify*: a resolution change doesn't
  replace the pending event, so it takes effect at the next one).

Why not PPU-style here: the frame sequencer is 1 event per 32768 cycles, so an always-pending
one is free. The sample event is 1 per 512 by default — 64× faster — and would become the
machine's earliest event even with sound off, breaking the "earliest event is the PPU's"
assumption and waking halt every 512 cycles. Hence `Apu::write` takes the scheduler, the one
register path the frame sequencer deliberately avoids.

## Direct Sound: the FIFOs

The two Direct Sound FIFOs (`Fifo`, in `apu.rs`) are the sixth and seventh sources. A CPU or
DMA write queues bytes; a **timer** clocks playback, not the DAC. `Hardware` calls
`Apu::timer_overflow` after a `TimerEvent::Overflow`, and each FIFO whose `SOUNDCNT_H` timer
select (bits 10/14) matches moves one byte to its replay byte (`fifo_samples`). `sample_tick`
mixes that byte at the FIFO's volume, weighted ×4 (its share); the DAC holds it between timer
ticks.

*verify*: an empty queue repeats the last byte. GBATEK's sound-DMA procedure covers only the
non-empty case (and the half-empty DMA request); repeating is the modelling choice, the
alternatives being silence or a mute.

When a pop leaves the queue at or below half (16 bytes), `timer_overflow` calls
`Dma::request_fifo`: the DMA channel that feeds it (`DMA1` for A, `DMA2` for B) runs one 4-word
(16-byte) `Special` burst per request. So the timer does both of the procedure's jobs — move the
byte, and at half pull the next 16.

The trigger is a **direct call**, not `Signals`: the FIFOs live in `Apu`, which is itself
dispatched as `Event::Apu`, so `Signals` can't also hold `&mut Apu`. `Hardware` is where the
PPU→DMA triggers already live, so the timer→FIFO wiring joins it.

## Host output

The DAC's samples leave through `yagbae_core::audio`:

- **`Queue`** (`audio.rs`): a bounded lock-free SPSC ring of `Sample` (two 10-bit codes). The
  APU pushes `last_sample` after each sample event; the host drains it. Full drops the newest
  (counted by `dropped`); empty reads short. A `Source` — `Psg(0..3)` or `Fifo(0..1)` — selects
  one input for a *stem* (`Apu::set_solo`), a debug render of a single source.
- **`Resampler`** (`audio/resampler.rs`): a band-limited interpolator (a Hann-windowed sinc, in
  a table, linear-interpolated) from the DAC's rate to the device's. One kernel does up- and
  downsampling: `rho = max(1, ratio)` stretches it and drops its cutoff to the device's Nyquist,
  so the `SOUNDBIAS` resolution crossing 1 isn't a mode switch.
- **`Output`** (`audio/output.rs`): the shared driver — the consumer plus a resampler, `fill`
  into a `[Sample]` at the device rate, stopping (an underrun) when the queue runs dry. The
  frontend's cpal callback and the headless `wav` both run it; only the sink differs.
- **The sinks**: `yagbae-frontend/src/audio.rs` (cpal, f32 or i16, an output volume, the per-frame
  `SOUNDBIAS` rate and bias), and `yagbae-headless`'s `wav` (stereo 16-bit PCM, with `solo`).

`Sample` converts to the device formats with `to_i16`/`to_f32`, both taking the DAC's *current*
`bias` (so a non-default `SOUNDBIAS` bias stays centred); a non-default bias clips at the far
end rather than wrapping.

The queue is **not** machine state: `Hardware.audio` sits beside `timeline`/`profile`, so a save
state carries the APU (registers, `last_sample`, the Direct Sound FIFOs) but not the transport —
`Gba::enable_audio` hands the host the consumer end.

## Debugging

`ApuState` (`state.rs`) and `device apu` (`headless.md`) print the chip: the control registers,
the master enable, the DAC's rate, bias and depth, each channel (registers, playing, volume,
clock reload, length) and each FIFO (timer, volume, replay byte, queued). The register layer
also shows in the shared machinery: APU IO appears in the timeline, the profile, and — until
`Owner::Apu` existed — the missing-hardware view, which is how the gating gaps were found.

For sound specifically: `yagbae-headless wav` dumps a bounded capture (`solo ch1..ch4|a|b` for one
source), the frontend's `F10` overlay shows the transport's health (`underruns`, `dropped`), and
a test runs a known tone through the whole path and checks its frequency (Goertzel).

## Not yet

The chip's spec is in: the sampling cycle (rate), bias and depth (`SOUNDBIAS`), the gating, and
the host output are all built. What's left is *verify* work (the list above) and *host*
concerns that aren't the APU's: the frontend's pacing by the audio buffer (`frontend.md`, step
5), and the DAC's resolution rounding (we truncate the low bits — a one-line change if hardware
rounds).

## Tests

Each module tests its own contract; the pieces are pure and testable exactly because they're
decoupled.

- **Registers** (`apu.rs`, `tests.rs`): store/read masks, byte writes, Wave RAM round-trip, the
  FIFO byte order and resets, the `SOUNDCNT_X` clear and its gate (writes ignored, reads 0 while
  off), the `SOUNDBIAS` bias and depth reaching the mixer, the unused gaps reading 0, and that
  the sound block stops being missing hardware.
- **Square**: the duty fractions (1/2/4/6 of 8) and the 8-step period, the duty field wrapping,
  and `restart` returning to step 0.
- **Wave RAM**: which bank the window reaches (and bank 1 while off), halfword/byte lanes, a
  full rotation returning to the start, and one bank rotating without the other.
- **Noise**: the seed, the first outputs and the 32767/127 periods.
- **Envelope**: loading its fields, saturating up and down, step-time-0 = off.
- **Sample clocks**: the reload formulas, `Divider` counting/reload-waiting/restart, `advance`
  equalling that many `tick`s (its per-cycle reference), and that frequency writes and triggers
  reach the clocks.
- **Levels**: every channel at its full scale, the gains (mute/25/50/75/100%, 50/100%), the
  global master/PSG gains, and the gain/level distinction.
- **Mixer**: silence at the bias, a PSG channel's quarter, the FIFO ×4 share, the enables per
  side, the master/PSG volumes, the DAC depth (the top bits, a 6-bit grid), a custom bias, and
  clipping at both ends of the DAC's range.
- **Frame sequencer**: each unit's rate and phase over a cycle, and that the cycle repeats.
- **Length**: the complement load, the flag, expiry at zero, and reload-only-at-zero.
- **Sweep**: the pacing, increase and decrease, and the overflow that stops a channel.
- **Clocked** (through `Hardware`): the envelope at 64 Hz, length expiry and the status bits,
  the sweep's frequency change and overflow, the master-enable gate, the sample event's period
  following `SOUNDBIAS`, and the scheduling/polling equivalence — the same `(time, event)`
  stream and the same channel/length/sweep state.
- **Direct Sound**: a timer overflow moves a FIFO byte and repeats it when empty, a reset clears
  the replay byte, the timer select gates it, a FIFO feeds the mix at its ×4 share, and a
  half-empty queue pulls a DMA refill (`dma.md`: four 32-bit units, fixed destination, count and
  type ignored, `Special` timing only).
- **Audio queue** (`audio/tests.rs`): FIFO order across a wrap, the full/empty policy, the cursor
  wrap, a differential trace against a `VecDeque`, and a cross-thread run.
- **Resampler** (`audio/resampler/tests.rs`): identity at ratio 1, a constant at every ratio, a
  reconstructed sine, the downsampling rejection, look-ahead, rate changes, the output count.
- **Output driver** (`audio/output/tests.rs`): ratio 1, an underrun, a partial read, a constant at
  every ratio, a rate change — the shared driver both sinks run.
- **Host path** (`audio/tests.rs`): the `Sample` conversions take the DAC's bias, and a known tone
  lands at its frequency through the queue and resampler (Goertzel). Plus a real ROM that turns
  sound on and fills the queue.

## Order of work

1. **Registers and dispatch** (`Owner::Apu`, `0x060`–`0x0A6`), read/write behaviour. **Done.**
2. **Wave RAM** — two banks, the bank the window reaches, and the physical rotation.
   **Done.**
3. **Waveform generators** — square duty, noise LFSR (the y axis, decoupled from timing).
   **Done.**
4. **Write-only field storage** — the frequency (and length) fields kept, reads masked. Found
   by the sample clocks reading zero. **Done.**
5. **Sample clocks** — the shared `Divider` and the per-channel reloads. **Done.**
6. **Envelope** — the shared square/noise volume, wired to triggers. **Done.**
7. **Levels and gains** — normalized `Level`, distinct `Gain`, unsigned magnitudes. **Done.**
8. **Mixer** — scale each source, sum, bias, clip. **Done.**
9. **Frame sequencer** — the APU as a `Clocked` producer (512 Hz): length, sweep and envelope.
   **Done.**
10. **Sample event** — the `SOUNDBIAS`-paced producer: the channel catch-up and `Control::mix`
    into `last_sample`. **Done.**
11. **Direct Sound** — the timer-clocked FIFO pop into the mix, and the half-empty DMA refill
    (the `Special` 4-word burst). **Done.**
12. **`SOUNDBIAS`/DAC** — the sampling cycle as the rate, and the bias and depth in the mixer.
    **Done.**
13. **Host output** — the `Queue` (a lock-free SPSC ring), the windowed-sinc `Resampler`, the
    shared `Output` driver, and the sinks: the frontend's `cpal` stream and the headless `wav`.
    **Done.**
14. **Debug taps** — `device apu`, the `wav` stems (`solo`), the transport-health overlay, and
    the Goertzel tone test. **Done.**
