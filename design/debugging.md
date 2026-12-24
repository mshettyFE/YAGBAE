# Debugging

What a debugger needs to see and control, and what that implies for `Gba`'s interface. A
debugger is a more demanding user of the core than the frontend, so designing for it early
keeps internals from leaking out piecemeal.

## Status

| # | Design consequence | State |
|---|---|---|
| 1 | `run` returns why it stopped (`Stop`) | `FrameDone`, `Breakpoint(addr)`, `Watchpoint(hit)`, `StepLimit` |
| 2 | Side-effect-free inspection (`peek` / `poke`, pure IO reads) | **done** |
| 3 | Snapshots instead of leaked internals (`CpuState`, per-device views) | **done**: CPU, PPU, interrupts, wait states, scheduler, timers, keypad, DMA |
| 4 | Hot-path hooks that cost nothing when unused (watchpoints) | **done**: one check per access when none are set |
| 5 | Tracing as a runtime feature (CPU steps, events, IO accesses, one merged timeline) | **done**; ROM harness dumps it on failure |
| 6 | All state `Clone`, later serializable (save states, rewind) | **done**: `Clone` with a fork test, and `MachineState` serializable (`savestate.md`) |
| 7 | Disassembler (checked by reassembling with `as`) | **done**: in every CPU step of the timeline |

## What to see

**CPU**
- All registers, every bank; CPSR and SPSRs decoded (mode, flags, I/F/T).
- Pipeline contents and the next fetch's access type.
- Disassembly around PC, ARM or THUMB (the decoder exists; needs a formatter).
- **Instruction trace**: a ring buffer of the last N `(PC, opcode, state)`.
- Call stack (track `BL` / returns).
- Exception log: IRQ / SWI / undefined entries and where from.

**Memory**
- Hex view of any region, read **without side effects**: no cycles charged, no events run, no
  register reactions (a debugger looking at `IF` must not acknowledge anything).
- Pokes, to patch values while testing a theory.
- The region map with names (`GBA_MEMORY_MAP` has them).

**Devices**
- IO registers by name with decoded bitfields
- Per-device state: PPU (line, flags), interrupts (`IE` / `IF` / `IME`), `WAITCNT` decoded;
  later DMA channels (with their latched internal copies) and timers.
- Scheduler: `now`, the pending queue, and a timeline of handled events (today's
  `cfg(test)` `event_log`).

**Graphics (later)**: tile, palette, background map and sprite viewers; layer toggles (**done**: `Gba::set_layer_hidden`, the four backgrounds and OBJ).

## What to control

- Step one instruction; step over a call; run to an address; run a frame.
- Breakpoints on PC.
- **Watchpoints** on memory reads / writes, including IO ("stop when something writes
  `DISPSTAT`").
- Stop on IRQ entry, or on an unpredictable case (a runtime version of the `strict` feature).

## Comparison and replay

- Save states and "rewind a few frames" — **done**: `Gba::machine` / `restore` (ROM-free) and
  `save_state` / `load_state` (`savestate.md`), the frontend's state slots and its `Rewind` ring
  (`frontend.md`, step 3).
- Deterministic replay from an input log (maybe).
- **Trace diffing** against a reference emulator (maybe)

## Design consequences

1. **Run control says why it stopped.** `run(max_steps) -> Stop` replaces "run a frame" as
   the primitive; `run_frame` is "run until `FrameDone`".
2. **Inspection is separate from the `Bus`.** `Hardware` gets side-effect-free `peek` /
   `poke`, and every device a way to be read without reacting: the IO dispatch needs a pure
   read path next to the real one. Decide before DMA and timers add more side-effecting
   registers.
3. **Snapshots, not internals.** A designed view (`gba.cpu_state() -> CpuState { registers,
   cpsr, spsrs, mode, pipeline }`, and one per device) instead of exposing `Reg`,
   `RegisterFile` and friends. Replaces the `pub(crate) Gba::register` stopgap.
4. **Hooks cost nothing when unused.** Breakpoints are one check per step. Watchpoints sit
   in every memory access, so they need one "any watchpoints?" check, or a compile-time
   `debugger` feature; that decides how the access path is written.
5. **Tracing is runtime-toggleable**, not only `cfg(test)`.
6. **All state is `Clone`**, and the machine is serializable: save states, rewind, "fork the
   machine to try something". `Clone` everywhere; `MachineState` (`savestate.md`) serialises the
   machine to CBOR.
7. **A disassembler**: `Display` for `ArmInstruction` / `ThumbInstruction`, validated against
   `objdump` the way the decoder was.

## Profiling (implemented: accesses per address)

Tracing and profiling are two views of the same activity, hooked into the same choke points:

- **Trace** (`trace`, the timeline): *what happened, in order*: recent history, bounded.
- **Profile** (`profile`): *how much, of what, where*: totals over the run, no order.

**Recording is map-agnostic**: every bus access counts under `(aligned address, size, kind)`,
where kind is `Fetch` (via `Bus::fetch16` / `fetch32`), `Read` or `Write`. Nothing about the
memory map is decided while recording; meaning comes afterwards.

**Analysis is classification**: `Profile::filter(predicate)` keeps the entries a predicate
accepts, and views are filters. `Gba::missing_hardware()` classifies each address with the
memory map: unmapped (open bus), or IO touching a register no device implements
(`io::implemented`, the dispatch's own ownership table; a word access covering an implemented
and an unimplemented register is kept). Other analyses are other filters, e.g. fetches only,
sorted by count, give hot spots and coverage.

- **Toggled**: `enable_profile()` / `disable_profile()` (frees the counts); off by default.
  Recording is a map update on every access, every fetch included: on `thumb.gba`, 60 frames
  take ~55 ms without it and ~110 ms with it, in release. Off, one check per access.
- **Program accesses only**: recorded in the bus path, so debugger peeks and pokes never count.
- `Gba::profile()` returns a copy in address order; `Display` prints one line per entry
  (`0x04000004  half  read   x5361`).
- The ROM harness profiles each test ROM, and a failure's message includes the
  missing-hardware view.

On `thumb.gba` (60 frames): 2.5 million accesses at 1,728 `(address, size, kind)` entries; the
missing-hardware view is one `DISPCNT` write (still plain storage); the hottest fetches are the
final idle loop (`0x0800_0AAC`..`0x0800_0AB4`, ~826,000 each).

Earlier version, replaced: counters classified *while recording* (an IO-register site, an
unmapped-block site). That baked one question into the data; recording raw addresses and
classifying afterwards answers any question about the same data.

## 1. Run control 

```rust
pub enum Stop { FrameDone, Breakpoint(u32), StepLimit }

impl Gba {
    pub fn run(&mut self, max_steps: u64) -> Stop;
    pub fn run_frame(&mut self);                    // until FrameDone, through breakpoints
    pub fn add_breakpoint(&mut self, addr: u32);
    pub fn remove_breakpoint(&mut self, addr: u32);
}
```

- **Stop reasons in priority order per step**: a breakpoint is checked *before* a step (the
  instruction hasn't run), the frame end *after* it, the step limit when the steps run out.
- **Breakpoints stop before their instruction**, at `CPU::next_instruction_address()` (the
  address of `pipeline[0]`). A breakpoint on the instruction `run` *starts* at doesn't stop
  it, so calling `run` again after `Stop::Breakpoint` executes that instruction and continues;
  in a loop it stops again next time round.
- **`run_frame` runs through breakpoints**: it's for frontends, which want whole frames.
  A debugger calls `run` and handles each `Stop`.
- `step` is private: one step is `run(1)`.
- Not yet: a breakpoint on an instruction that an IRQ pre-empts stops there anyway (the IRQ
  is taken when resuming); breakpoints on IRQ entry itself. Watchpoints: see below.

## Watchpoints (implemented: stop after the access)

```rust
gba.add_watchpoint(Watchpoint { range: 0x0400_0004..=0x0400_0005, kind: WatchKind::Write });
match gba.run(u64::MAX) {
    Stop::Watchpoint(WatchHit { by, access, value }) => { /* who (Master::Cpu { pc } or Master::Dma { channel }), what, which value */ }
    _ => {}
}
```

Breakpoints decide from the next PC alone; a watchpoint needs the access's effect (address,
size, read or write, value). The CPU doesn't need to expose that: every access already goes
through `Hardware::read_as` / `write`, the profiler's choke point, where all of it is known.
`Hardware` keeps the watchpoints (`watch::Watches`) and notes the first matching access;
`Gba::run` takes it after each step and stops with who made the access.

- **Stops after the instruction.** The CPU runs whole instructions, so a watched write has
  landed by the time `run` returns, and an `ldm` / `stm` has finished all its transfers. For
  the state before, rerun from a clone and break at the hit's `pc` (`Master::Cpu`). Stopping *before* an
  access would need an instruction that can pause midway and resume, a CPU interface change
  not worth making for this. (GDB's hardware watchpoints also report after the instruction.)
- **Kinds as GDB's**: `Read` (`rwatch`), `Write` (`watch`), `Access` (`awatch`). Instruction
  fetches never match: that's what breakpoints are for. Debugger peeks and pokes never match.
- **Ranges match bytes**: an access hits if any byte it covers (from its aligned address) is
  in the range, so a word access at `0x0400_0004` hits a watchpoint on `0x0400_0006`.
- **One hit per step**: the first matching access; later ones in the same instruction are
  dropped. A step that both hits and ends the frame stops for the watchpoint; the next `run`
  stops for the frame after one more step.
- The value is the one read, or the one written as the CPU sent it (before byte-write quirks
  of the target, e.g. VRAM's duplicated bytes).
- Cost when none are set: one emptiness check per access.
- DMA's accesses go through the same path and hit too. The stop comes after the unit, and the
  hit says which channel made the access (`Master::Dma { channel }`) instead of giving a `pc`.

## 2. Inspection (implemented)

```rust
impl Gba {
    pub fn peek8(&self, addr: u32) -> u8;   // and peek16, peek32
    pub fn poke8(&mut self, addr: u32, data: u8);   // and poke16, poke32
}
```

- **Each access is split into "what's there" and "what accessing it does".** `Hardware::load`
  (`&self`) is the value; `Hardware::read` adds the side effects of a real access: running due
  events before IO (the sync point) and charging the cycles. `store_at` / `write` likewise.
  `peek` is `load` alone, so it can't drift from what the bus reads.
- **The IO dispatch's read side is pure** (`io_read` takes `&self`): every device's `read`
  already was, so only the dispatch changed, and running due events moved out of it into the
  bus path, which is where the sync point belongs.
- **`peek` shows the state as of the last sync point.** Between `run` calls that's current
  (events run after every step); mid-access a due event may not have run yet, by design.
- **`poke` writes without time or events, and can patch BIOS and ROM** (within the loaded
  ROM), unlike the bus. **Poking an IO register is writing it**: it reacts as to any write
  (poking `IF` acknowledges). A raw "set the register's stored value" would need a second,
  reaction-free setter per device; not worth it until a debugger wants it.
- One method per size on `Gba`, like the bus: the generic `peek::<T>` needs the crate-internal
  `Width` trait.
- Not yet: devices with read side effects (none so far; later e.g. the sound FIFOs or serial
  data registers) will need `read` split the same way, a pure peek next to the reacting read.

## 3. Snapshots

Each part of the machine gives a snapshot: a plain value describing it now.

- **Owned, not borrowed.** `gba.cpu_state()` returns a copy built on demand, not a struct of
  references into the CPU, so a debugger can keep it across steps with no lifetime tying it
  to `Gba`. The big use is **diffing**: snapshot before a step and after, show what changed;
  traces and "what did this instruction do" are built that way.
- **Shared value types, not mirrors.** The small types snapshots are made of (`Mode`, `Psr`,
  `Flags`, `Interrupt`, `Event`, `PpuEvent`) are the emulator's own, re-exported from
  `yagbae_core::state`. A first version mirrored each as a separate public type, to keep
  internals private; that duplicated their definitions and decoding and needed a conversion
  `match` per type, for a public interface whose only user is our own frontend. They're
  small, stable, plain data, so sharing them costs nothing; renaming them once to public
  quality (`Mode::User` not `USR`, `Interrupt` not `Irq`) was cheaper than keeping two copies.
  Snapshot *structs* remain only where they assemble or decode something stored differently:
  `CpuState`'s banks, `WaitState`'s decoded wait states, `InterruptState::pending`.
- **Raw and decoded**: debuggers want `DISPSTAT = 0x0538` *and* "VBlank IRQ enabled, LYC 5,
  in HBlank", so snapshots carry raw register values next to their decoded fields.
- **Not save states.** A snapshot is a read-only, possibly lossy view, for looking at. A save
  state must be complete and restorable (internal latches, the polling-mode dot counter).
  Keeping them separate stops snapshots from having to expose everything, and save states
  from being shaped by what's nice to display.
- **One getter per device** (`cpu_state()`, later `ppu_state()`, `interrupt_state()`,
  `wait_state()`, `scheduler_state()`), each cheap. A combined `MachineState` later if
  whole-machine diffs per step turn out useful.

| Snapshot | Contents |
|---|---|
| `CpuState` | `registers: [u32; 16]` as the current mode sees them; the banked registers of every mode (`Banks`); the CPSR as a `Psr`; the five SPSRs raw (software can put invalid mode bits there; decode with `Psr::try_from_bits`, which returns `None` for those); the pipeline (next instruction's address and the two fetched opcodes) |
| `PpuState` | line, HBlank / VBlank, `DISPSTAT` as read + decoded enables, match line, whether it matches |
| `InterruptState` | `IE`, `IF`, `IME` raw + `pending`: the sources requested *and* enabled, as `Interrupt`s in bit order |
| `WaitState` | `WAITCNT` raw + wait states per ROM window (`RomWaits`: non-sequential, sequential) and for save memory, + the prefetch-enable bit |
| `SchedulerState` | `now`, the pending queue as `(time, Event)`, earliest first |
| `KeypadState` | the keys held (`Keys`), `KEYINPUT` as read, `KEYCNT` raw + decoded (watched keys, IRQ enable, AND / OR as `all_watched`), whether the condition holds now |

Each device's conversion is a `state()` next to it (`Ppu::state`, `Interrupts::state`, ...),
reached through `Hardware` to `Gba::{ppu,interrupt,wait,scheduler}_state()`. The value types inside them are the emulator's own (see "Shared value types" above).

`CpuState` replaced the `pub(crate) Gba::register` stopgap; tests read
`gba.cpu_state().registers[n]`.

## 5. Tracing

Recent history, kept in bounded ring buffers, switched on and off at runtime. For answering
"how did it get here?" and "what did the game do to this device, and what happened next?".

### One ring per kind, merged when read

Kinds of history differ wildly in volume: events are ~2 per scanline, but a game waiting for
VBlank reads `DISPSTAT` every ~10 cycles, and a 32 KB DMA is 8,000 units. One shared bounded
ring would let the noisiest kind push everything else out, including the register write that
set things up. So each kind gets its own ring and capacity:

- **CPU steps**, recorded by `Gba`'s loop but stored in the same `Timeline` (see below).
- **Hardware timeline** (`Hardware`): **events** and **IO accesses** (done), later **DMA**
  (as start / end records, not per unit; per-unit detail an opt-in if ever needed).

The order *between* kinds is still the point ("wrote `DMA3CNT_H`, then `HBlankStart`, then the
transfer"), but that needs a merged *view*, not shared storage:

- **A shared sequence number** stamps every entry, across rings. `time` alone can't order
  entries within one cycle (an IO write and an event due that cycle); the counter records the
  order they actually happened in.
- **`timeline()` merges** the rings by sequence number, at read time: the cost is paid only
  when someone looks.
- Caveat: rings cover different spans (IO might reach back half a frame, events ten), so the
  early part of a merged view can have events with no IO beside them. A dump should mark
  where each ring's coverage starts.

### Shape: a generic record, not a trait

```rust
struct Record<K> { seq: u64, time: u64, what: K }   // what every kind shares

struct Timeline {
    next_seq: u64,                     // the shared counter
    events: Ring<Record<Event>>,
    io: Ring<Record<IoAccess>>,
    // later: dma: Ring<Record<DmaTransfer>>
}
```

The shared part is data (sequence number, time), so it lives once in `Record<K>`; each kind
is just its payload type plus a `From` into the public `TimelineKind`. Recording and merging
are written once, generic over the payload. A trait (`fn seq(); fn time()`) would be
implemented identically by every kind. One may appear later for per-kind *recording policy*
(e.g. collapsing thousands of identical `DISPSTAT` reads into one entry with a count, or
filtering IO by offset), which really does differ by kind.

### IO entries

`IoAccess { direction, offset, size, value }`, as `TimelineKind::Io(IoAccess)` in the merged
view (the payload type is public and shared by the ring and the view, like `Event`).

- **One entry per bus access the program made**: a word store to `IE` is one entry, though
  the dispatch splits it into two halfword registers. That's the program's view, which is
  what a trace is for.
- **Recorded in the bus path** (`Hardware::read` / `write`), not in the pure `io_read`:
  `io_read` is shared with `peek`, and debugger peeks and pokes aren't the program's history.
  RAM and ROM traffic isn't recorded.
- **After due events run**, so a read that syncs an event appears *after* it: the merged
  order shows the event, then the read that saw its effect.
- `time` is when the access started (before its cycles are charged).
- Text form: `        5000  io read  0x04000004 = 0x0012`, the value at the access's width.

### CPU step entries

Stored as a third ring **inside `Timeline`**, next to events and IO, rather than in a separate
structure in `Gba` as first planned: that way it shares the sequence counter with no plumbing,
steps merge exactly with device entries, and one toggle (`enable_timeline`) covers it all.
`Gba::step` records each step **before** it runs (`Hardware::trace_step`), so the merged
order is: the instruction, the IO accesses it made, the events due after it. Whether the step
takes an IRQ comes from `CPU::takes_irq`, which `step` itself uses, so the trace can't disagree
with the CPU. Payload `CpuStep { kind, address, opcode, cpsr }` (+ the record's `time`), as
`TimelineKind::Cpu(CpuStep)`; text form
`          64  cpu arm   0x08000000  e3a00001  cpsr nzcv ift sys` (THUMB opcodes as 4 digits; a
step that took an IRQ ends `IRQ taken instead`).

| Field | Why |
|---|---|
| `kind` | `Instruction`, or `Interrupt` for a step that takes an IRQ (it executes nothing, so logging `pipeline[0]` would show an instruction that never ran); later other exception entries |
| `address` | where it ran from |
| `opcode` | **raw**: decoded only when looked at (the decoder is pure), so recording is a few stores |
| `cpsr` | before the step: ARM or THUMB (needed to decode), whether a conditional instruction actually ran (its condition + these flags), the mode |
| `time` | to line up with the timeline |

About 24 bytes each: 64K instructions is ~1.5 MB. Registers are **not** recorded per
instruction (64+ bytes each); the path answers "how did it get here", and single-stepping
with `CpuState` diffs answers "what did this change".

### Input entries

A fifth ring, `input`: each change in the keys held, as `TimelineKind::Input(Keys)` (the keys
held from then on). Recorded by `Hardware::set_keys` **only when the keys change**: a frontend
sets them every frame, and repeats would fill the ring and bury the presses. A few per second
at most, so 1024 entries by default is minutes of play. They mark when each press arrived
relative to the program's `KEYINPUT` reads and the keypad IRQ, which is what replay debugging
needs. Text form: `          64  input held A+Start` (or `-`). The same change is what
`Gba::set_keys` appends to the replay recording's `InputLog` (`start_recording`), from one
place.

### Backup entries

A sixth ring, `backup`: what the game's accesses did to the cartridge's save chip, as
`TimelineKind::Backup(BackupCommand)`, the only trace of saving (backup writes aren't IO).
One entry per **completed command**, not per step (Flash's unlock writes and EEPROM's bits
aren't entries): SRAM writes; Flash ID mode on / off, byte writes (with the byte **stored**,
which differs from the one written when it wasn't erased first), sector and chip erases, the
bank; EEPROM read and write requests, recorded when they run (at the first read after their
bits). And writes that went nowhere: **no chip** (no backup detected or given: the usual reason
saves don't work), a Flash write no command expects, bits that aren't an EEPROM command.
Offsets are in the chip (Flash: across its banks). Debugger pokes aren't recorded. A burst when
the game saves (SRAM and Flash a byte at a time), nothing otherwise: 256K entries by default,
a whole 128 KB Flash save twice. Text form: `     1234567  backup flash write 0x00010 = 0x3c,
stored 0x30 (not erased first)`.

### Behavior

- **Off by default, and off costs nothing**: no memory, one predictable `if` per record site.
- **Enabling allocates** the rings, each sized separately by
  `TimelineCapacity { events, io, steps, dma, input, backup }` (the kinds differ hugely in
  volume; `default()` is about 9 frames of events, 64K IO accesses, 64K CPU steps, 64K DMA
  units, 1024 input changes and 256K backup commands;
  `all(n)` one size for every ring); **disabling frees** them.
  Switchable between `run` calls at any time; recording starts from that point.
- **Bounded**: when a ring is full, its oldest entry goes.
- **Reading copies**: `Gba::timeline()` returns the merged entries, oldest first, as a `Vec`,
  like a snapshot.
- **Text dump**: `Gba::timeline_dump()` — the merged entries, oldest first, one `Display` line
  each, under a header naming each ring's coverage (the cycle its oldest entry reaches back to).
  `None` when tracing is off.
- **Event entries** are stamped with the event's **due** time (it's handled at the next sync
  point, at or after it).
- The timeline replaces the `cfg(test)` `event_log`: the scheduler equivalence test enables
  it with a large capacity and compares the two modes' timelines.

### Uses

- **The ROM test harness dumps the timeline on failure** (done): it records the last 48 steps,
  32 IO accesses and 16 events, and a failure's message ends with them, one per line. Without
  a BIOS a failing ROM prints its result via an SWI into empty memory, so the harness stops at
  the SWI and IRQ vectors (breakpoints at `0x08`, `0x18`), and the dump ends with the call
  rather than with frames of zero-filled memory. A tiny synthetic failing ROM checks the dump.
  Each step line includes its disassembly (item 7).
- Planned: device tests (DMA, timers) print the timeline on failure.
- The dump marks each ring's coverage (done): `Gba::timeline_dump`'s header names where each
  ring starts, since the rings cover different spans (the caveat above).

## 6. Clone

`Gba` derives `Clone`, and so does everything in it: the CPU and register file, `Hardware` (its
memories are boxed slices, its devices plain data), the scheduler's queue, and the debugging
state (breakpoints, timeline). A clone is an independent copy of the whole machine.

- **Fork test** (`gba/tests.rs`, `clone`): run `thumb.gba` partway, clone, run both the same
  way, and compare everything observable after each stretch: CPU state, every device
  snapshot, time, the timeline, and IWRAM / palette / VRAM / OAM read with `peek`. They must
  stay identical. A determinism check too: nothing in a step may depend on anything but the
  machine's own state. (`thumb.gba`, not `arm.gba`: the latter runs an unpredictable case on
  purpose, which `strict` rejects.)
- **Independence test**: poking, breakpointing and running the clone leaves the original
  exactly as it was.
- **Done: serialization** (`savestate.md`). `MachineState` derives `Serialize` / `Deserialize`
  and saves to CBOR; the ROM, BIOS and debugging state are deliberately outside it. For rewind
  and state slots, prefer `Gba::machine` / `restore` — it excludes the ROM, where a whole `Gba`
  clone copies it.

## 7. Disassembler

`cpu::disassemble(address, opcode, thumb) -> String` (`cpu/disassembler.rs`): decode with the
existing pure decoder, then format. Used by `TimelineEntry`'s `Display` for CPU steps, with the CPSR shown through `Psr`'s
`Display` (uppercase letter = bit set: `NZCV`, then `IFT`, then the mode; raw hex if the mode
bits are invalid):

```text
          64  cpu arm   0x08000000  e3a00001  mov r0, #1                               cpsr nzcv ift sys
```

- **Syntax: UAL as GNU `as` accepts it** (`.syntax unified`): mnemonic, then `s`, then the
  condition (`addseq`); `r0`–`r12`, `sp`, `lr`, `pc`; hex immediates (single digits decimal).
  Close to modern `objdump`, minus its aliases (`push` for `stmdb sp!`, `svc` for `swi`, `ip`
  / `fp` / `sl` register names).
- **The address resolves what's PC-relative**: branch targets print as absolute addresses (ARM:
  this + 8 + offset; THUMB: this + 4 + offset), and PC-relative loads and THUMB's
  `add rd, pc, #n` get the address they reach as an `@` comment, so the line still assembles.
- **What the syntax can't say goes in a comment**: nonzero should-be-zero fields (a compare's
  Rd, which with Rd = PC even matters; MOV/MVN's and MUL's Rn; THUMB BX's Rd), and the W bit of
  a post-indexed halfword transfer.
- No syntax at all: undefined encodings print as `.word` / `.short`; a halfword store with a
  signed kind as `.word` plus a comment; each THUMB BL half on its own
  (`bl (1/2): lr = pc + 0x5000`), since joining them needs the neighbouring entry.

### Validation: reassemble and compare

Rather than matching `objdump`'s text (aliases, decimal immediates, register names would all
need normalising), the output is fed back to the assembler, a stricter check that needs no text
matching: `thumb_` / `arm_reassembles_to_the_same_instructions` (`--ignored`; needs the `arm-none-eabi`
toolchain, skipped without it) disassembles **all 65,536 THUMB opcodes** and **50,000 random
ARM opcodes** (condition NV excluded: reserved on ARMv4), assembles each set with `as`, links at
`0x0800_0000` so branch targets resolve, and compares every line with its original: the same
bits, or bits that decode to the same instruction (after normalising what the syntax can't
distinguish: a rotated immediate's rotation, the comment-only fields above, and THUMB forms
`as` substitutes, like `adds rd, #n` for `adds rd, rd, #n`).

The ARM side is a scalable fuzzer, set up like the CPU burn-in: `DISASM_OPCODES=n` (default
50,000) and `DISASM_SEED=s` choose the sample, `DISASM_BATCH=n` (default 10,000) the opcodes per
assembler run; batch `b` draws from `rng_for(seed, b)`, so batches are independent and run on
all cores, with progress every 10 seconds and the merged report at the end (`DISASM_REPORT=path`
to keep it). A mismatch needs no replay: its opcode is in the report and disassembly is
deterministic. E.g.
`DISASM_OPCODES=10000000 cargo test --release -p yagbae-core arm_reassembles -- --ignored --nocapture`.

**Exhaustive sweep (`DISASM_ALL=1`): all 4,026,531,840 ARM opcodes except condition NV, 0
mismatches** (3,551,270,820 exact, 354,620,370 equivalent, 120,640,650 refused, in the same
no-syntax categories; 703 s in release on 20 cores, in 40,266 batches of 100,000). With the
exhaustive THUMB check, every opcode the ARM7TDMI can encode is covered, except ARM's reserved
NV slice (`0xF000_0000..`; see `cpu_execute.md`, unpredictable cases).

Earlier campaign: **10 million ARM opcodes, 0 mismatches** (8,819,608 exact, 880,457 equivalent,
299,935 refused, all in the no-syntax categories below; ~3 s in release on 20 cores). Its first
run found one more `as` substitution: `add rd, pc, #x` without S, for large x, comes back as
`sub rd, pc, #-x` (the same value modulo 2^32); now normalized. When `-x` isn't encodable `as`
refuses the line instead ("invalid constant (...) after fixup", 193 lines).

Result at the default sizes: **0 mismatches**. THUMB 60,822 exact + 441 equivalent; ARM 43,983 exact + 4,462
equivalent. Lines `as` refuses are listed by reason for review; reviewed, they're all
encodings with no valid syntax (empty register lists, the BL halves, PC where it's
unpredictable, `msr` with no fields, overlapping `swp` registers), plus `add rd, pc, #large`
lines that `as` itself mishandles ("invalid constant after fixup", see the campaign above). The first runs found 6
groups of differences, all fixed: three were `as` choosing an equivalent encoding, three were
information the text silently dropped (MUL's Rn, BX's Rd, a post-indexed halfword's W bit; now
comments).
