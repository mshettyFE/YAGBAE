# DMA

The second bus master. Expands `system.md` section 6 (which stays as the summary) into the
device, its interfaces, and the tests. Hardware facts from GBATEK ("DMA Transfers").

DMA is the first thing besides the CPU that drives the bus, so the interfaces built around
"the CPU is the only master" (the loop, `run`'s steps, breakpoints, the trace, watchpoints)
each have to say what happens when the other master runs. That's most of this doc.

## Hardware

Four channels, DMA0 highest priority. Each has 12 bytes of registers at
`0x0B0 + 12 * n`:

| Offset | Register | Notes |
|---|---|---|
| +0 | `DMAxSAD` (word, write-only) | Source. DMA0: 27 bits (internal memory only); DMA1–3: 28 bits |
| +4 | `DMAxDAD` (word, write-only) | Destination. DMA0–2: 27 bits; DMA3: 28 bits (can write the cartridge) |
| +8 | `DMAxCNT_L` (half, write-only) | Unit count. DMA0–2: 14 bits, 0 means 0x4000; DMA3: 16 bits, 0 means 0x10000 |
| +10 | `DMAxCNT_H` (half) | Control, below |

`DMAxCNT_H`:

| Bits | Field |
|---|---|
| 5–6 | Destination control: 0 increment, 1 decrement, 2 fixed, 3 increment and reload on repeat |
| 7–8 | Source control: 0 increment, 1 decrement, 2 fixed, 3 prohibited |
| 9 | Repeat |
| 10 | Unit: 0 halfword, 1 word |
| 11 | Game Pak DRQ (DMA3 only) |
| 12–13 | Start: 0 immediately, 1 VBlank, 2 HBlank, 3 special (sound FIFO for DMA1/2, video capture for DMA3) |
| 14 | IRQ at end |
| 15 | Enable |

Behaviour:

- **Internal registers.** When enable goes 0 -> 1, SAD, DAD and the count are copied into internal
  registers; the transfer works on the copies. Writing SAD/DAD while a channel runs changes
  only what the next enable copies.
- **A transfer** is `count` units, each a read at the source then a write at the destination,
  stepping each address by the unit size as its control says. Word transfers force both
  addresses down to word alignment, halfword ones to halfword alignment.
- **At the end:** if IRQ is set, request `Dma0..3`. If repeat is set (and the start isn't
  immediate), stay enabled: reload the count, and the destination too when its control is
  3; the source carries on from where it stopped. Otherwise clear the enable bit.
- **Triggers:** VBlank start; HBlank start on visible lines only (0–159, *verify*: GBATEK's
  GBA section doesn't say whether HBlank DMA runs during VBlank; only its NDS section says
  "paused during V-Blank"); and **special**: on DMA1/2, a sound-FIFO refill request.
- **Sound FIFO (DMA1/2, special):** the destination is `FIFO_A`/`FIFO_B`; a request transfers
  **4 words (16 bytes)**, the source stepping and the destination fixed. GBATEK says the count
  and transfer-type bit are **ignored**, so it isn't bounded by `CNT_L`, and on repeat the source
  carries on — looping the sample buffer is the game's job. After the burst the channel goes
  inactive but stays enabled, waiting for the next request (`Dma::request_fifo`).
- **Priority:** lower-priority channels are paused until higher ones complete (GBATEK,
  below). A channel that becomes active while a lower one runs takes over after the current
  unit; the lower one resumes afterwards. The "after the current unit" granularity is from
  emulator testing (mGBA, NanoBoyAdvance), not GBATEK.
- **When channels overlap.** The CPU is stopped during a transfer, so it can't start a second
  one; overlap comes from triggers, which keep arriving because time passes:
    - a trigger during a long transfer: HBlank DMA0 (per-line effects) during a DMA3 copy
      longer than a line, or sound FIFO DMA1/2 during anything. Routine in games.
    - two channels with the same trigger (both VBlank, or both HBlank): the lower number runs
      first.
    - rarely: one `stm` enabling two immediate channels (our model has both pending after the
      instruction, DMA0 first; on hardware the first may start mid-`stm`), or a DMA writing
      the DMA registers.
- **Timing:** `2N + 2(n-1)S + xI`, i.e. the first read and write are non-sequential, the rest
  sequential, at the regions' wait states and bus widths; plus 2 internal cycles, 4 if both
  addresses are in the cartridge (GBATEK, below).
- **Stopping a channel** (clearing enable, the `(true, false)` case of `Dma::write`):
    - *By the CPU*: only ever a channel that's enabled but waiting for its trigger, or one
      already finished, since the CPU is stopped while any channel is active (a preempted
      one included). It cancels the wait: `active = false`. Correct (GBATEK: "The user may
      also clear this bit manually in order to stop the transfer").
    - *By a DMA writing the DMA registers*: the only way to clear enable mid-transfer, e.g.
      DMA3 copying over its own `CNT_H`, or DMA0 clearing a preempted DMA3's. We stop the
      channel after that unit (or drop the preempted one). Unknown on hardware, which may
      keep an internal running flag apart from the visible bit; GBATEK doesn't say. Routed
      through the `strict` unpredictable cases ("Order of work", step 3).
- **The CPU is stopped** while any channel runs. Time passes, events run; an IRQ requested
  meanwhile is taken after the DMA ends.
- **Reads**: `CNT_H` reads back (bits 5–15; bit 11 only on DMA3), with enable reflecting
  whether the channel is still on. The write-only registers read 0 for now. GBATEK: a word
  that's wholly write-only (`SAD`, `DAD`) reads as open bus, and `CNT_L` reads 0 since the
  word's other half (`CNT_H`) is readable; the open-bus part comes with the IO readability
  table (`bus.md`).

### GBATEK, quoted

From "GBA DMA Transfers" (read from the mGBA-hosted mirror, `mgba-emu.github.io/gbatek`):

> The GBA includes four DMA channels, the highest priority is assigned to DMA0, followed by
> DMA1, DMA2, and DMA3. DMA Channels with lower priority are paused until channels with higher
> priority have completed.
>
> The CPU is paused when DMA transfers are active, however, the CPU is operating during the
> periods when Sound/Blanking DMA transfers are paused.

(The second sentence means between a repeating DMA's triggers, e.g. waiting for the next
HBlank, not during a transfer.)

> Keep in mind that DMA channels of higher priority may offhold sound DMA. [...] Thus DMAs
> with higher priority should not be operated for longer than 0.25ms. (This problem does not
> arise for HBlank transfers as HBlank time is limited to 16.212us.)

> Specifies the number of data units to be transferred, each unit is 16bit or 32bit
> depending on the transfer type, a value of zero is treated as max length (ie. 4000h, or
> 10000h for DMA3).

> After changing the Enable bit from 0 to 1, wait 2 clock cycles before accessing any DMA
> related registers.

> The SAD, DAD, and CNT_L registers are holding the initial start addresses, and initial
> length. The hardware does NOT change the content of these registers during or after the
> transfer. The actual transfer takes place by using internal pointer/counter registers.

> The DMA Enable flag (Bit 15) is automatically cleared upon completion of the transfer. The
> user may also clear this bit manually in order to stop the transfer (obviously this is
> possible for Sound/Blanking DMAs only, in all other cases the CPU is stopped until the
> transfer completes by itself).

> Except for the first data unit, all units are transferred by sequential reads and writes.
> For n data units, the DMA transfer time is: 2N+2(n-1)S+xI. Of which, 1N+(n-1)S are read
> cycles, and the other 1N+(n-1)S are write cycles, actual number of cycles depends on the
> waitstates and bus-width of the source and destination areas [...]. Internal time for DMA
> processing is 2I (normally), or 4I (if both source and destination are in gamepak memory
> area).

Not in GBATEK's GBA section, so still from emulators or *verify*: when a preempting channel
takes over (after a unit), whether a preempted channel resumes non-sequentially, and HBlank
DMA during VBlank.

## The device: `Dma`, a state machine without memory

`hardware/dma.rs`. A field of `Hardware`, like the other devices. It holds the four channels'
visible registers and internal copies, and decides *what* to transfer; `Hardware` does the
transfer, through its own access path. Splitting it this way keeps `Dma` testable without
memory, and keeps one memory path for both masters (`system.md`: same wait states, IO
dispatch, quirks, profiling, watchpoints).

```rust
pub(crate) struct Dma { channels: [Channel; 4] }

/// One unit to move, decided by the highest-priority active channel.
pub(crate) struct Transfer { channel: usize, source: u32, destination: u32, size: Size, access: Access }

impl Dma {
    pub fn read(&self, offset: u32) -> u16;
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask);  // enable 0 -> 1 copies into the internal registers; immediate channels go active
    pub fn trigger(&mut self, timing: StartTiming);                          // VBlank / HBlank: matching enabled channels go active
    pub fn active(&self) -> bool;
    pub fn next(&self) -> Option<Transfer>;                           // the unit the highest active channel moves next
    pub fn done(&mut self, transfer: &Transfer, interrupts: &mut Interrupts);  // step addresses and count; at the end, IRQ / repeat / disable
}
```

- `access` is `NonSeq` for a channel's first unit, and for the first after another channel
  preempted it (*verify*); `Seq` after. Each channel keeps a `sequential` flag: set by its own
  unit, cleared when another channel moves one, and cleared at the end of a transfer (whatever
  starts it next, the CPU will have used the bus in between).
- Implemented choices GBATEK doesn't settle (*verify*): source control 3 ("prohibited") steps
  like increment; addresses wrap within the channel's width (27 or 28 bits); an immediate
  channel with repeat set ends disabled. `Transfer`'s addresses are aligned to its size; the
  internal registers keep the written (possibly misaligned) bits.
- Startup cost: charged by `Hardware` before a transfer's first unit, as internal cycles: 2,
  or 4 when both addresses are in the cartridge (ROM or SRAM). Up front is a choice: GBATEK
  gives only the total (*verify*). `Transfer::first` marks that unit: set by the enable and at
  the end of a transfer (a repeat's next one), not by preemption, so a resumed channel is
  non-sequential without paying it again.

`Hardware::dma_step()`: take `dma.next()`, `read::<T>` the source, `write::<T>` the
destination (same `access` for both), `dma.done(..)`. Generic over `T` by matching on the
transfer's size.

**Triggers from the PPU** go through `Signals`, which gains `dma: &mut Dma` next to
`interrupts`. `Ppu::on_event` calls `signals.dma.trigger(StartTiming::HBlank)` at `HBlankStart` on
visible lines and `StartTiming::VBlank` entering line 160. Both timing modes reach `on_event`, so
the polling equivalence test covers DMA triggers for free.

**After DMA, the CPU's next access is non-sequential**, whatever the CPU asked for: the bus
was used in between. `Hardware` keeps a flag set by `dma_step` and cleared by the next CPU
access, which it charges as `NonSeq`. The CPU stays unaware of DMA.

## The loop, and what "a step" means now

`Gba::step` picks the master:

```rust
if self.hardware.dma_active() { self.hardware.dma_step(); }   // one unit
else { /* the CPU instruction, as now */ }
self.hardware.run_due_events();
```

The debugging interfaces each need a rule for DMA steps:

- **`run(max_steps)`**: a step is one unit of work by either master, so a DMA unit counts.
  `run(1)` is then "advance the bus by one unit", which is what a debugger single-stepping
  through a DMA wants; "run until the CPU executes one instruction" is a later helper.
- **Breakpoints are checked only before a CPU step.** Today `run` checks the next PC before
  every step. During a DMA, PC doesn't move, so a breakpoint on the instruction after the
  enabling `str` would stop on every unit, and resuming would never get past it. Rule: check
  breakpoints when the CPU is about to run, and skip the check on the first step of a `run`
  (as before). So a `run` that starts mid-DMA (the last one hit its step limit there) does
  stop at a breakpoint after the DMA: it didn't start on that instruction.
- **Trace**: a DMA unit is recorded as its own step kind, `TimelineKind::Dma(DmaStep {
  channel, source, destination, size })`, in its own ring (`TimelineCapacity::dma`) on the
  shared sequence. Recorded before the unit moves, like a CPU step, so its IO accesses follow
  it. No value: it's only known mid-unit (an IO entry shows it when either end is a register).
- **Watchpoints**: DMA accesses hit them (same path). `WatchHit` gains who made the access:
  `by: Master::{Cpu { pc }, Dma { channel }}` replacing `pc`. The stop comes after the unit.
- **Profile**: DMA reads and writes count as `Read` / `Write`; no change. (A `master` in the
  key would separate them; not needed yet.)
- **Frame done** mid-DMA stops `run` as usual; the next `run` continues the transfer.

## Not yet

- Special start timing: video capture (DMA3) never, probably.
- Game Pak DRQ (DMA3 bit 11): no cartridge uses it in practice.
- Open bus: the last value DMA moved should become the open-bus value, by updating the latch
  CPU fetches already update (`bus.md`, "Open bus").
- Where exactly the startup cycles fall (before the first unit, as now, or partly between
  units), and whether the ~2 cycles between the enabling write and the transfer (`system.md`)
  are the same cycles: needs hardware timing tests.
- The starting window. GBATEK: "After changing the Enable bit from 0 to 1, wait 2 clock
  cycles before accessing any DMA related registers", and it lists "DMA lockup when stopping
  while starting ???" as unknown. Our enables and disables are instant, so enabling then
  disabling within those cycles just cancels; hardware may misbehave or hang. Only code
  ignoring GBATEK's rule can hit it, and back-to-back `strh`s from ROM are already further
  apart.
- DMA-specific quirks: DMA reads of BIOS returning the last BIOS-fetched value; DMA to/from
  `0x0000_0000`–`0x01FF_FFFF` (DMA0 SAD restrictions); EEPROM access through DMA3 (with save
  types).

## Tests (all text: registers, memory, time, the timeline)

`Dma` alone (no memory):

- Register decoding and read-back; write-only registers read as decided above.
- Internal registers: SAD written after enable doesn't change the running transfer.
- Address stepping for each source/destination control and both sizes; alignment forcing.
- Count 0 means the maximum, per channel width; address widths masked per channel.
- End: IRQ requested only with bit 14; enable cleared, or repeat with count (and
  destination when control 3) reloaded.
- Priority: with two active channels, `next` picks the lower number; the other resumes after.
- Triggers: VBlank / HBlank activate only matching enabled channels; immediate goes active on
  enable.

`Hardware` / `Gba` (programs written with the existing `rom(&[opcodes])` helper, results read
with `peek`):

- An immediate DMA copies memory, and the CPU doesn't execute during it (a register counter
  in the program shows no instruction ran between the enabling `str` and the copy's end).
- Cycle cost: `2N + 2(n-1)S + 2I` for IWRAM -> EWRAM against the wait-state tables.
- An HBlank DMA runs once per visible line and not during VBlank (timeline: one DMA step
  group after each `HBlankStart`, lines 0–159).
- Preemption: an HBlank DMA0 during a long DMA3 copy; the timeline shows DMA3 units, DMA0's,
  then DMA3's again.
- The IRQ at the end, taken by the CPU only once the DMA is over.
- The debugging rules above: breakpoint after the enabling `str` stops once; `run(1)` moves
  one unit; a watchpoint on the destination reports `Master::Dma`.
- DMA into IO: a DMA writing `DISPSTAT` goes through the dispatch (the path is shared).
- Scheduler equivalence (polling vs scheduling) with an HBlank DMA running.

Reference ROMs later: mGBA's test suite has DMA tests, but reports on screen, so they wait
for the PPU.

## Order of work

1. `Dma` registers and dispatch (`Owner::Dma`), internal registers, read-back; tests. **Done.**
2. `next` / `done`: stepping, counts, end-of-transfer, priority; tests. **Done.**
3. `Hardware::dma_step`, the loop, the post-DMA non-sequential access; immediate DMA tests.
   Plus the unpredictable case: a DMA write into the DMA registers (`0x0400_00B0`–`0DF`)
   calls an unpredictable-case function, which panics under `strict` and otherwise lets the
   write happen as now. `strict_violation!` is private to `cpu/unpredictable.rs`, so it
   moves to the crate root, shared by the CPU's cases and a new `hardware/unpredictable.rs`
   for the hardware's. **Done.** A unit that disables its own channel: `done` leaves the
   channel stopped, no IRQ even with bit 14 still set.
4. Triggers through `Signals`; HBlank/VBlank tests, preemption, equivalence. **Done.** A
   trigger reaching a channel still running from the previous one changes nothing (it carries
   on with the count it has). The trigger is handled at the sync point after the event's
   time, so the first unit runs on the next step: up to one CPU instruction late.
5. Debugging rules: breakpoint check, `TimelineKind::Dma`, `WatchHit` master; tests. **Done.**
6. Timing (startup cost) and its test. **Done.**
7. Sound FIFO (special) timing: `request_fifo`, the fixed 4-word burst, and the APU's
   half-empty request. **Done.**
