# Timers

Four 16-bit counters, the second producer on the scheduler after the PPU. Expands the timer
rows of `scheduler.md` ("Producers and consumers") into the device, its interfaces, and the
tests. Hardware facts from GBATEK ("GBA Timers", read from the mGBA-hosted mirror,
`mgba-emu.github.io/gbatek`).

What's new compared with the PPU: the program decides when a timer's events happen. The PPU's
events follow a fixed rhythm from power-on; a timer's overflow depends on values the program
writes (start, prescaler, reload), so register writes reschedule events. And the counter is
readable at any moment, so a running timer's value is computed from time when read.

## Hardware

Four timers, 0–3, each with two halfword registers at `0x100 + 4 * n`:

| Offset | Register | Notes |
|---|---|---|
| +0 | `TMxCNT_L` | Write: the reload value. Read: the current counter |
| +2 | `TMxCNT_H` | Control, below |

`TMxCNT_H`:

| Bits | Field |
|---|---|
| 0–1 | Prescaler: 0 every cycle (F/1), 1 every 64, 2 every 256, 3 every 1024 |
| 2 | Count-up timing (cascade): count the previous timer's overflows instead. Not used in `TM0CNT_H` |
| 6 | IRQ on overflow |
| 7 | Start |
| 3–5, 8–15 | Not used |

Behaviour (GBATEK, paraphrased):

- **Writing `CNT_L` sets the reload value only**; the counter keeps counting. The reload is
  copied into the counter when the timer overflows, and when start goes 0 -> 1.
- **One 32-bit write** setting the reload and starting the timer starts it from the *new*
  reload. Our IO dispatch splits a word write into the low halfword then the high one, so the
  reload lands first and this falls out.
- **Reading `CNT_L`** gives the current counter, or the value it stopped at if the timer is
  stopped.
- **Overflow** (0xFFFF -> 0): the counter reloads; with bit 6, `Timer0..3` is requested (`IE` /
  `IF` bits 3–6). A reload of 0xFFFF with prescaler F/1 overflows every cycle.
- **Count-up timing**: the prescaler is ignored; the counter increments each time the timer
  below overflows. GBATEK: "This function cannot be used for Timer 0 (as it is the first
  timer)." Chains: timer 1 counting timer 0, timer 2 counting timer 1, and so on.
- **Sound**: timers 0 and 1 set the Direct Sound sample rate. `SOUNDCNT_H` bits 10 / 14 pick
  timer 0 or 1 for FIFO A / B; each overflow of the chosen timer consumes a sample and may
  request a FIFO refill by DMA1/2 (DMA's "special" start timing). Not yet.

Not in GBATEK, so from emulators or *verify*:

- **Prescaler phase.** Whether F/64 counts 64 cycles from the moment the timer starts, or from
  a free-running divider shared by all timers (so the first tick can come early). We count from
  the start.
- **Start delay.** Emulators report the counter starting a cycle or two after the enabling
  write. We start it at the write.
- **Changing the prescaler or the cascade bit while running.** Whether the partial prescaler
  count is kept or lost. We rebase: the counter keeps its current value and counts on with the
  new setting from the write.
- **`TM0CNT_H` bit 2**: whether it reads back as written or as 0. We store and read it back but
  never cascade timer 0.
- **Reading `CNT_L` on the overflow cycle itself**: 0 or the reload.

## The device: `Timers`

`hardware/timers.rs`. One device for all four timers, a field of `Hardware`. All four in one
struct means cascade stays inside the device: timer 0's overflow handler increments timer 1
directly, with no producer-to-producer signal (which `Signals` doesn't allow, and doesn't need
to).

```rust
pub(crate) struct Timers {
    timers: [Timer; 4],
    /// Which way counters are kept: computed (scheduling) or counted (polling). The same
    /// read means different things in the two modes, so the device has to know.
    timing: Timing,
}

struct Timer {
    reload: u16,
    control: u16,
    /// Scheduling mode, running, not cascaded: the counter was `base` at time `since`. The
    /// counter now is computed from those.
    /// Stopped or cascaded: the counter itself, in `base` (nothing to compute).
    base: u16,
    since: u64,
    /// Polling mode only: cycles counted towards the next prescaler tick.
    prescaler_count: u32,
}

pub enum TimerEvent { Overflow(usize) }    // in `Event`, after `Ppu`

impl Timers {
    pub fn new(timing: Timing) -> Timers;
    pub fn read(&self, offset: u32, now: u64) -> u16;
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, scheduler: &mut Scheduler);   // at `scheduler.now`
    pub fn state(&self, now: u64) -> TimerState;
}

impl Clocked for Timers { ... }
```

### The counter: computed or counted

- **Scheduling mode**: a running, non-cascaded timer stores no counter, only `base` and
  `since`. Its value at `now` is `base + (now - since) >> shift`, where `shift` is 0, 6, 8 or
  10 for the prescaler. (Wrapping past an overflow that's due but not handled yet only happens
  for a debugger's `peek` between sync points, since a bus access runs due events first; the
  formula then wraps through the reload.)
- **Polling mode**: `poll` counts every cycle. `prescaler_count` reaches the prescaler, the
  counter (in `base`) increments; on 0xFFFF -> 0 it reloads and pushes `Overflow(n)`.
- **Cascaded timers** count in `base` in both modes, incremented by the handler of the timer
  below's overflow (shared code).
- `read` takes `now` so it stays pure (`&self`), like every device's `read`: the same path
  serves the bus and `peek`.

### Overflow: the event

- `TimerEvent::Overflow(n)` for non-cascaded running timers, scheduled at
  `since + (0x10000 - base) << shift`.
- `on_event(Overflow(n))` (both modes): request `Timer n` if bit 6; then the cascade: the next
  timer, if it's running and counting up, increments, and if that overflows too it reloads
  and its own `Overflow(n + 1)` follows as an event due now (`Signals::follow_up`), handled
  right after at the same sync point: its IRQ, and on up the chain. So every overflow is an
  event in the timeline. `schedule_next` does nothing for a count-up timer's overflow.
  (Later: tell the sound FIFOs.)
- `schedule_next(Overflow(n), at)` (scheduling mode): the counter is the reload from `at`:
  `base = reload`, `since = at`, then schedule the next overflow from there. From the due time,
  so a late sync never drifts.
- A reload written mid-period takes effect at the next overflow, so `CNT_L` writes never
  reschedule. (`scheduler.md` lists "reload" as a rescheduling write; it's only `CNT_H`.)

### Writes that reschedule

`CNT_H` writes are the scheduler's third filling moment (`scheduler.md`, "Register writes
that change timing"). In scheduling mode, after a write to timer `n`'s control:

| Change | Effect |
|---|---|
| start 0 -> 1 | `base = reload`, `since = now`; schedule `Overflow(n)` unless counting up |
| start 1 -> 0 | freeze: `base = counter(now)`; cancel `Overflow(n)` |
| prescaler or count-up bit, while running | rebase: `base = counter(now)`, `since = now`; reschedule (or cancel, if now counting up) |
| IRQ bit only | nothing: it changes what the handler does, not when |

- **Passing the scheduler to a write.** Today IO writes reach a device with only its value and
  mask. `io_write16` gets `Owner::Timers` and calls `self.timers.write(offset, value, mask,
  &mut self.scheduler)`; the write's time is `scheduler.now`. `Timers` knows its timing mode,
  so it predicts only when scheduling (polling never predicts). Splitting the borrow works
  since both are fields of `Hardware`.
- **Not an exception to "handlers can't schedule".** That rule keeps polling from running the
  prediction too. A write isn't a handler, and in polling mode the write predicts nothing, so
  the equivalence test still compares real predictions against counting.
- The write's `now` is the start of the access: `store_at` runs before `charge`. Reads the
  same.

### Same-cycle order

`Event` orders by device, then the device's own event: `Ppu` before `Timer`, and
`Overflow(0)` before `Overflow(3)`. Both modes queue by the same order, so they agree. When
it matters (later: a timer overflow requesting sound DMA on the same cycle as an HBlank DMA
trigger), DMA's own priority decides which channel runs first, not the event order.
*verify* once both exist.

## Debugging

- **Snapshot**: `Gba::timer_state() -> TimerState`, per timer: the counter now, the reload,
  the prescaler, cascade, IRQ, running. Like `PpuState`.
- **Timeline**: `Overflow(n)` events appear with the others; the IO ring shows `TMxCNT`
  reads with their values (the counter at that moment). Nothing new to record.
- **Profile, missing hardware, watchpoints**: through the shared access path, nothing new.
  `0x100`–`0x10E` stop showing up as missing once `Owner::Timers` exists.

## Not yet

- Sound FIFOs: **done** — timer 0/1 overflows clock the Direct Sound FIFOs (`apu.md`), and the
  half-empty request runs DMA1/2's `Special` burst.
- Start delay and prescaler phase: once hardware timing tests settle them (above).

## Tests

`Timers` through `Hardware` (as the PPU's, in both timing modes, reading the counter via the
bus):

- Read-back: `CNT_H` reads its bits, `CNT_L` reads the counter, not the reload.
- Stopped: writing `CNT_L` changes nothing readable; starting loads the reload.
- Counting at each prescaler (`F/1`, `/64`, `/256`, `/1024`): the counter at chosen times.
- One word write setting the reload and starting: counts from the new reload.
- Stop freezes the counter; restarting reloads it (doesn't resume).
- Overflow: at `(0x10000 - reload) << shift` after the start, then every period after; IRQ
  only with bit 6. Reload 0xFFFF at F/1: an overflow every cycle.
- `CNT_L` written while running: the current period is unchanged, the next one uses it.
- Changing the prescaler while running: the counter carries on from its value.
- Cascade: timer 1 counts timer 0's overflows, ignoring its prescaler; a full chain up to
  timer 3; timer 0's count-up bit does nothing.
- Closed form: a free-running timer read at random times (long gaps included) matches
  `reload + ((t - start) >> shift) % period`, like the PPU's.
- Equivalence: scheduling vs polling with a random IO driver (random `TMxCNT` writes and
  reads at random times, all four timers, cascade included). The timelines match: every
  overflow at the same time, every read with the same value. Writes are what exercise the
  rescheduling.
- `peek` of a running timer between sync points, past a pending overflow: wraps through the
  reload.

`Gba` (a ROM program, results read with `peek` and the timeline):

- A program starts a timer with its IRQ enabled and spins: the IRQ is taken, at the predicted
  time (within an instruction).

## Order of work

1. `Timers` registers and dispatch (`Owner::Timers`), stopped behaviour: reload, control
   read-back, start loading the reload. No time yet. Tests. **Done.** `read` / `write` don't
   take `now` or the scheduler yet; they gain them in steps 2 and 3.
2. Counting: the computed counter (scheduling), `poll` counting (polling), reads at each
   prescaler; stop freezing. Tests. **Done.** Overflows already wrap through the reload in
   both modes (no event or IRQ yet). Until step 3, a reload written while running changes the
   computed counter after earlier overflows too (no rebase at the overflow); until step 5, so
   does a prescaler change. `poll` is a plain method until `Timers` implements `Clocked`.
3. Overflow: `Event::Timer`, scheduling on start, `schedule_next` on overflow, IRQ; the
   polling side; closed-form and equivalence tests. **Done.** Every `CNT_H` write reschedules
   (the IRQ bit alone just schedules the same time again); rebasing on a prescaler change is
   still step 5.
4. Cascade. Tests. **Done.** Count-up overflows were first handled inline, inside the lower
   timer's handler, so the timeline missed them; now each is a follow-up event (above), at the
   time of the overflow that caused it, recorded right after it.
5. Writes while running: rebasing on prescaler / count-up changes, `CNT_L` mid-period; the
   random-IO equivalence test. **Done.** Rebasing resets polling's partial prescaler count too
   (scheduling loses it by restarting `since`), so the modes agree; only the random-write
   equivalence test can catch one of them forgetting. Its driver is biased (reloads of at most
   256 counts, start set 3 writes in 4) so it covers over 1000 overflows; it asserts that, and
   that the timeline dropped nothing.
6. `TimerState` snapshot; the `Gba` IRQ test. **Done.** `Gba::timer_state()` returns one
   `TimerState` per timer (`[TimerState; TIMERS]`).
