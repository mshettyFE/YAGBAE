# System Machinery

The pieces between "the CPU and memory work" and "a ROM runs": the top-level loop, the event
scheduler, IO register dispatch, interrupts, PPU timing, and DMA (designed now, built after the
ROM test, because it shapes the loop). First target: jsmolka's
`arm.gba` / `thumb.gba` running to completion through the real machinery, with no test-only
hooks. Builds on `meta.md` (the `GBA { CPU, Hardware }` split); the scheduler has its own doc,
`scheduler.md`.

## Goal and test

- The test ROMs end by waiting for VBlank (polling `DISPSTAT`), printing the result, and
  spinning in `idle: b idle`. The result is in R12 (`arm.gba`) / R7 (`thumb.gba`): 0 = pass,
  otherwise the failing test's number.
- The ROM test: `Gba::new(rom)`, run a fixed number of frames, check the register. Same API
  the frontend uses; nothing is instrumented.
- ROMs (MIT, ~10 KB each) copied into `gba-core/tests/roms/` so the check runs on every
  `cargo test`.

Test number ranges, for reading failures: ARM 1 conditions, 50 branches, 100 flags, 150
shifts, 200 data processing, 250 PSR transfer, 300 multiply, 350 single transfer, 400
halfword transfer, 450 swap, 500 block transfer. THUMB in `thumb/thumb.asm`.

## 1. Top level: `Gba`

```rust
pub struct Gba { cpu: CPU, hardware: Hardware }

impl Gba {
    pub fn new(rom: Vec<u8>) -> Gba;   // skip-BIOS start for now
    pub fn run_frame(&mut self);       // until the PPU reaches the next VBlank
}
```

Main loop: each iteration picks which bus master runs next, lets it do one unit of work, then
runs due events.

```text
loop:
    if a DMA channel is active:  hardware.dma_step()     // one unit, highest priority first
    else:                        cpu.step(&mut hardware, hardware.irq_line())
    hardware.run_due_events()
```

- Two bus masters, DMA over CPU: while DMA runs the CPU is stopped (no execute, no fetch).
  Later, halt fits the same shape: CPU halted and no DMA active means jump `now` to the next
  event. So the loop's job is "who drives the bus next: DMA, CPU, or nobody".
- Until DMA exists, the first branch is never taken; the loop is written this way from the
  start so adding DMA doesn't restructure it.
- The CPU only knows the `Bus` trait and the IRQ input. Everything else lives in `Hardware`.
- `run_frame` stops on a "frame done" signal the PPU raises at VBlank start, rather than
  counting cycles itself, so frame boundaries come from one place.
- Skip-BIOS start (`CPU::skip_bios()`): what the BIOS leaves behind before jumping to the
  cartridge. System mode, IRQ/FIQ enabled; SP = `0x0300_7F00` (System/User), `0x0300_7FA0`
  (IRQ), `0x0300_7FE0` (Supervisor); branch to `0x0800_0000` (pipeline flush). The test ROMs
  need the stack: their result check starts with `stmfd sp!, {r0-r12}`.

## 2. Scheduler

Absolute time plus a queue of pending device work, filled either by prediction (scheduling,
the real mode) or by cycle counting (polling, the validation reference). Design, sync points
and the equivalence test: `scheduler.md`. Implemented in `hardware/scheduler.rs`.

## 3. IO register dispatch

`Target::Io` accesses go to `Hardware::io_read16` / `io_write16` instead of a plain array.

```rust
fn io_read16(&mut self, offset: u32) -> u16;
fn io_write16(&mut self, offset: u32, value: u16, mask: u16);  // mask = bytes being written
```

- **Halfword granularity**, because the registers are 16-bit. A word access is two halfword
  accesses (low then high). A byte read takes one byte of the halfword.
- **Byte writes carry a mask** (`0x00FF` or `0xFF00`) instead of read-modify-write: some
  registers react to the write itself (`IF` acknowledges written 1 bits; DMA/timer control
  start things), so writing back the unchanged byte would be wrong.
- Dispatch is a `match` on the offset, calling the owning device. Each device stores its own
  registers and applies its own read-only / write-only bits.
- **Fallback**: offsets nobody owns yet go to the existing 1 KB array, so games reading back
  an unimplemented register see what they wrote. Shrinks as devices are added.
- `WAITCNT` (`0x204`) writes decode into `WaitStates`. The decoder gets back the tests removed
  from `waitstates.rs` (every field, and `0x4317` = the common "3/1" setting).

Initial owners:

| Offset | Register | Owner |
|---|---|---|
| `0x000` | `DISPCNT` | `Ppu` (stored; used by rendering later) |
| `0x004` | `DISPSTAT` | `Ppu` |
| `0x006` | `VCOUNT` (read-only) | `Ppu` |
| `0x200` | `IE` | `Interrupts` |
| `0x202` | `IF` (write 1 to acknowledge) | `Interrupts` |
| `0x204` | `WAITCNT` | `WaitStates` |
| `0x208` | `IME` | `Interrupts` |

## 4. Interrupts

```rust
struct Interrupts { enable: u16 /* IE */, flags: u16 /* IF */, master: bool /* IME */ }

enum Irq { VBlank, HBlank, VCount, /* later: Timer0..3, Serial, Dma0..3, Keypad, GamePak */ }
```

- `request(irq)` sets the `IF` bit. Devices call it; they never touch the CPU.
- `irq_line() = IME && (IE & IF) != 0`, passed to `cpu.step`. The CPU's own I bit is the
  CPU's business (already handled in `step`).
- `IF` writes clear the bits written as 1.
- The test ROMs don't use interrupts, but `DISPSTAT`'s IRQ-enable bits mean nothing without
  this, and it's small.

## 5. PPU timing (no rendering)

- Scanline: 1232 cycles = 960 visible + 272 HBlank. Frame: 228 lines = 160 visible + 68
  VBlank. One frame = 280,896 cycles.
- Two events per line: `HBlankStart` (at 960) and `LineEnd` (at 1232).
- `DISPSTAT` bits: 0 VBlank (lines 160–226; clear on 227), 1 HBlank, 2 VCount match
  (read-only, set by the PPU); 3–5 IRQ enables for those three; 8–15 the line to match.
- `HBlankStart`: set HBlank flag; request `Irq::HBlank` if enabled. Rendering of the line
  happens here later.
- `LineEnd`: clear HBlank, advance `VCOUNT` (wrapping at 228); update VBlank flag (request
  `Irq::VBlank` if enabled, and signal "frame done" when entering line 160); update VCount
  match (request `Irq::VCount` if enabled).
- Values from GBATEK ("LCD I/O Display Status"). Verified later by timing test ROMs.

## 6. DMA (design only; built after the ROM test)

Hardware (GBATEK "DMA Transfers"):

- Four channels; DMA0 highest priority, DMA3 lowest.
- Start timing: immediately on enable, at VBlank, at HBlank, or "special" (sound FIFO
  requests for DMA1/2, driven by timer overflows; video capture for DMA3).
- A higher-priority channel can preempt a lower one mid-transfer (classic case: HBlank DMA0
  during a long DMA3 copy).
- Transfers move one unit (halfword or word) at a time, through the same memory path as the
  CPU, at the same wait states, plus a short startup delay. Repeat channels re-arm for their
  next trigger.
- The CPU is stopped for the duration. Time passes, the PPU and timers keep running, and an
  IRQ raised meanwhile waits until the DMA ends.

Design:

- **One unit per loop iteration** (`dma_step`). Preemption falls out: the highest-priority
  active channel is re-picked every unit. Events run between units, so an HBlank arriving
  mid-copy is seen in time.
- **DMA uses `Hardware`'s generic `read::<T>` / `write::<T>` directly**, not the `Bus` trait.
  DMA lives inside `Hardware` (`meta.md`), so that path is the one memory path for both
  masters: same wait states, IO dispatch, and quirks. `Bus` stays the CPU's view.
- **Triggers mark channels pending**; they don't run anything:
    - `DMAxCNT` write with the enable bit going 0 -> 1, for immediate channels.
    - The PPU's `HBlankStart` / VBlank start call `dma.trigger(Timing::HBlank / VBlank)`.
    - Later, a sound FIFO request (on a timer overflow) for special channels.
  The startup delay is a fixed cost in `dma_step` (see below), not an event.
- Approximations, accepted for now:
    - An immediate DMA starts at the next instruction boundary, not the exact cycle after the
      triggering write. On hardware the transfer starts ~2 cycles after the write that sets
      the enable bit (GBATEK: wait 2 cycles before touching DMA registers again; the exact
      latency is from mGBA / NanoBoyAdvance testing). The CPU keeps running until its next bus
      access, which stalls until the DMA is done. Our loop puts the DMA between the enabling
      `str` and the next fetch, which is where the hardware puts it; only the 2-cycle gap is
      lost. Add it back as part of the fixed cost charged in `dma_step` (with the `xI`
      internal cycles), not as a scheduler event, so DMA stays independent of the timing
      model.
    - The CPU's first access after a DMA should be non-sequential (DMA used the bus in
      between). The CPU can't know; `Hardware` can, and charges that access as
      non-sequential whatever the CPU asked for. Same trick as the 128 KB ROM rule, and it
      keeps the CPU unaware of DMA.
- Open bus after DMA returns the last value DMA moved (the latching `meta.md` mentions); goes
  with the open-bus TODO in `hardware.rs`.

## Validation

Same idea as the CPU's THUMB/ARM equivalence: two implementations of one behavior, one simple
enough to trust, run side by side.

### Scheduler equivalence (polling reference)

Polling mode vs scheduling mode, compared after every step: see `scheduler.md`.

### PPU closed form

PPU timing is a function of absolute time: line = `(t / 1232) % 228`, dot = `t % 1232`. A
test checks `DISPSTAT`'s flags and `VCOUNT` against that formula at every IO read, with no
second implementation. Stops working once state depends on history (timer reloads, `IF`
acknowledges), which is what the polling reference covers.

### Unit tests

Per piece, listed in the order of work below.

## Order of work

1. Scheduler queue + tests (ordering, replacement, due-time rescheduling).
2. `Interrupts` + tests.
3. IO dispatch, with `WAITCNT` decoding and its tests back.
4. `Ppu` timing + tests (flags and `VCOUNT` across a frame, IRQ requests, frame done), the
   closed-form check, and the polling reference with the scheduler equivalence test.
5. `Gba`, `skip_bios`, `run_frame`, with the two-master loop (DMA branch empty for now).
6. ROM test with the two ROMs.
7. DMA (section 6), then timers.

## Not yet

- Halt (`HALTCNT`): not needed; the test ROMs spin in a branch-to-self.
- Timers, sound, keypad, serial: each should be "add an `Event` variant, a register
  range in the dispatch table, and an `Irq` variant".
- BIOS: real BIOS loading and HLE come after skip-BIOS works.
