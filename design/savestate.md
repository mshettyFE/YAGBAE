# Save states

The whole machine, to bytes and back: for the frontend's state slots, for the headless runner
(`headless.md`: go back to a moment and look again), and later for bug reports that start
mid-game and for rewind (`debugger.md`). Built: the in-memory `MachineState` (`Gba::machine` /
`Gba::restore`) and the on-disk CBOR form (`Gba::save_state` / `load_state`). The frontend's
slots come with it, and so does the `<name>.state` it writes beside a replay (`debugger.md`),
which the runner's `replay` loads (`headless.md`).

Not a byte-level spec: nothing but this emulator reads these states (save states aren't passed
between GBA emulators; `.sav` files are, and those stay the chip's raw contents,
`cartridge.md`). On disk it is a `MachineState`, serde-encoded as CBOR; this note pins down the
rules and how that format evolves.

## What's in a state

Everything that affects what the machine does next:

- **The CPU**: registers (every bank, every PSR), the pipeline, the next fetch's access type.
- **Memory**: EWRAM, IWRAM; palette RAM, VRAM, OAM (in the PPU).
- **Every device's internal state**, not only what its registers show: interrupts, wait
  states, the PPU (its line position, sprite stage, the frame being drawn), DMA (channels,
  latched counts and addresses), timers, the APU (the registers, each channel's waveform,
  envelope, length and sweep, the sample clocks, the Direct Sound FIFOs), system control (halt,
  stop), keypad (the buttons the host last set), serial.
- **The scheduler's pending events**, the bus latches (open bus, BIOS protection), and the
  DMA-used-the-bus flag.
- **The cartridge's changing parts**: the backup chip's command state (Flash step and mode,
  EEPROM progress) **and its contents**, the GPIO port and RTC (its time is emulated cycles, so
  it's state like any other). The backup *type* is written too, but on load it is reconciled to
  the type the ROM — or the host's override — gives the console, not the state's: which chip a
  cart has is not something a state may change, and a state made when detection got the type
  wrong must not put its (missing or wrong) chip back. A same-family size mismatch keeps the
  larger chip (**overallocated**), seeded with the state's contents, so a save is never
  truncated. The clock's *presence* is likewise the console's (the host decides it, via
  `games.toml`/`with_rtc`): a state's clock replaces the console's only when the console has
  one too.
- **The configuration the machine runs under**: timing and rendering modes. Small, and saved
  so a state never runs under a different setup.

## What isn't

- **The ROM and the BIOS.** Supplied by whoever loads the state, and checked against the
  header (below).
- **Debugging state**: the timeline, the profile, breakpoints, watchpoints. They belong to the
  session, not the machine. Loading keeps them: breakpoints, watchpoints and the profile as
  they are, and the timeline — a `state load` marker is appended and recording continues, so the
  trace keeps the run-up to the load and marks the break rather than losing it. (Only an
  explicit load marks the timeline; a capture through `machine()` is silent, or rewind's
  every-few-frames snapshots would fill it.)
- **The host's side and transients**: the save file path, pacing, the frontend's settings, the
  host audio queue (`Hardware.audio`, the transport to cpal/`wav`), `save_changed` and
  `took_interrupt`. A load clears `save_changed`, and resets
  `took_interrupt` — a minor tie-break, not load-bearing: it's a fact about the last *executed*
  step, which `step` recomputes before `run_until`'s `irq` condition ever reads it. Resetting
  only matters when no step follows a load (a restored Stopped machine, where `run_until`
  returns before stepping); it keeps the value from reporting the previous machine's step.

## The serialized value: `MachineState`

The thing that travels is a `MachineState`, not a `Gba`: the mutable machine alone, built from a
live console and applied back into one. `Gba` also holds the ROM and the BIOS (interchangeable,
supplied by the caller) and the session's debugging state; neither belongs in a file, so
neither is in `MachineState`. Making it a dedicated type — rather than `#[serde(skip)]`-ing fields
of `Gba` — is what keeps the boundary honest: the ROM and BIOS bytes live *inside* `Hardware`
(`Hardware::bios`, `Cartridge::rom`), in the same structs as state that must be saved, so a
derive-and-swap would overwrite them with empty slices.

`MachineState` is the `Cpu` plus the hardware's mutable half, `HardwareState`: `ewram`, `iwram`,
every device (`interrupts`, `wait_states`, `ppu` with its palette
RAM / VRAM / OAM, `dma`, `timers`, `system_control`, `keypad`, `serial`); the cartridge's
mutable half, `Save` (`kind`, `backup` — the chip's contents and command state, `gpio` — the RTC
behind it); the `scheduler` (`now` and its pending queue); the timing mode and the rendering
mode; and the bus `latches` and `dma_used_bus` flag.

Left out, and where each lives:

| Left out | Lives in | Owner |
|---|---|---|
| ROM bytes | `Hardware::rom` | the caller; identified by hash |
| BIOS bytes | `Hardware::bios` | the caller; identified by tag + hash |
| `save_changed` | `Hardware` | host bookkeeping; a load clears it |
| `breakpoints` | `Gba` | the session; kept on load |
| `watches` | `Hardware` | the session; kept |
| `timeline`, `profile` | `Hardware` | the session; kept (a load appends a marker to the timeline) |
| `took_interrupt` | `Gba` | a transient of the last *executed* step; reset on load |

`MachineState` is the shared unit for both halves: `Gba::machine(&self) -> MachineState` clones
the mutable half out (as of the last completed step — there is no time argument), and
`Gba::restore(&mut self, MachineState)` writes it back, leaving the ROM, BIOS and session state
alone, reconciling the backup and clock to the console's own (`Save::keep_console_backup`) and
clearing `save_changed`. `save_state` is then the header plus CBOR of
`self.machine()`; `load_state` is verify, decode, `restore`. Because a `MachineState` excludes
the ROM and BIOS, it — not a whole `Gba` clone — is the cheap unit for rewind and in-memory
state slots (a `Gba` clone copies the ROM).

It is **embedded**, not mirrored: `HardwareState` is the struct `Hardware` actually holds
(`Hardware { state: HardwareState, bios, rom, save_changed, timeline, profile, watches }`), and
the cartridge's mutable half is `Save` (`Cartridge { rom, save, save_changed }` is only the
input/builder). `machine()` / `restore()` are a clone/swap of `state`, so the compiler shows
exactly what lies outside the boundary and structural completeness is by construction. (The CPU
stays a sibling of `Hardware`, not a field of `MachineState`: it mutably borrows the hardware it
drives, so they must be disjoint fields.)

Because serde writes struct fields in declaration order and no field is a hash-ordered
collection (the scheduler's queue is a `Vec`; the only `HashMap` is in the excluded profile), a
given machine always serialises to the same bytes — which the byte round trip below relies on.

## The file

The whole file is **one CBOR item** (`StateFile`), a map of:

| Field | What |
|---|---|
| Magic | `GBAR`: tells a state from something else that happens to decode |
| Format version | `u16`; bumped only for a change the additive rules below can't absorb |
| ROM hash | CRC-32 of the ROM |
| BIOS | a tag (`none`, `built-in`, `dump`) and the CRC-32 of the bytes actually loaded |
| State | the `MachineState` |

The BIOS tag separates "no BIOS" (`--no-bios`) from a present one; the CRC catches a different
dump **or** a changed built-in BIOS (it runs code, so it's part of the machine). CRC-32 is the
standard reflected one (polynomial `0xEDB88320`, init and final `0xFFFFFFFF`), hand-written in
a few lines: an identity check, not security. Keeping the identity in the item itself, rather
than a fixed binary header before it, leaves the layout with one definition and no length
constant or byte offsets to keep in sync.

### CBOR, and how the format evolves

`StateFile` and `MachineState` derive `Serialize`/`Deserialize`, and the state is **CBOR**
through `ciborium`: binary, self-describing, with native byte strings for the memory regions.

CBOR encodes a struct as a map keyed by field name, which is what makes evolution **additive**:

- **New field** → carry `#[serde(default)]`; an old state without it decodes to the default, and
  an older build reading a newer state ignores the field it doesn't know. A new device is just
  a new defaulted field.
- **Renamed field or enum variant** → keep the old name readable with `#[serde(alias = "...")]`.
- **Removed field** → free once no reader looks for it; refused only if the default would
  silently mean the wrong thing.

So most changes need no version bump. (No `MachineState` type sets `#[serde(deny_unknown_fields)]`:
that would refuse a newer state's extra field and defeat the property.) The format version is
reserved for what the additive rules can't absorb: a value whose *meaning* changes, or a
rename/removal with no safe default, which needs an explicit conversion.

**Why CBOR, not `postcard`**: `postcard` is positional — no field names, so a reader can't skip
a field it doesn't know or notice one that's missing, and every refactor becomes an
unreadable-state break (the version churn above). CBOR's keyed maps are what make evolution
additive, and its byte strings hold a memory region with no base64. It is a standard, not
something we maintain.

**Determinism**: serde writes struct fields in declaration order and CBOR byte strings are
length-prefixed, so one machine always produces the same bytes — which the byte round trip below
needs. That is deterministic, though not necessarily RFC 8949 *deterministic encoding* (sorted
map keys); the stricter form matters only if a foreign implementation must reproduce the bytes,
which nothing does.

Two rules ride on top: the CBOR item must consume **all** the bytes (trailing data is a refusal,
not ignored), and the whole file is rejected before decoding if it exceeds `MAX_STATE_BYTES` (a
few MB, a small multiple of the ~520 KB a full machine needs), so a corrupt or hostile state
can't drive an unbounded allocation from a declared length.

## Loading

`Gba::save_state(&self) -> Vec<u8>` writes the `StateFile` as one CBOR item.
`Gba::load_state(&mut self, bytes: &[u8]) -> Result<(), StateError>` is **stage, verify,
swap**: nothing on `self` changes until the whole item has decoded and every check has passed.

1. **Decode the CBOR** into a fresh `StateFile` (and its `MachineState`): unknown fields are
   ignored and absent `#[serde(default)]` fields take their defaults; reject bytes that don't
   decode, any bytes left after the item, or a buffer past `MAX_STATE_BYTES`.
2. **Verify against `self`**: magic; format version equal to this build's; ROM CRC equal to the
   loaded ROM's; BIOS tag and CRC equal to the loaded BIOS's.
3. **Commit.** Only now: replace the CPU and the machine half of the hardware from the
   decoded `MachineState`; clear `save_changed`; append a `state load` marker to the timeline
   if recording was on; keep `breakpoints`, `watches` and the profile; reset `took_interrupt`.

Refused, with the console exactly as it was:

- **Not a state**: wrong magic, or bytes that don't decode.
- **Another version**: no conversion of older formats for now; the error names the state's
  version and this build's.
- **Another game or BIOS**: the tag or CRC doesn't match.
- **Trailing or oversized**: bytes after the CBOR item, or a buffer past the cap.

The order is the point: checks and decoding read a temporary `StateFile` beside `self`; the swap
in step 3 is the only mutation, so every refusal above leaves the console untouched.

## The save file

The backup's contents are part of the state, as on a real console: loading a state from
before the game saved gives the chip's contents from then. What reaches the `.sav` is the
frontend's choice, not the core's:

- **Loading never writes the save file by itself.** `save_changed` is cleared by a load.
- The next time the game writes its save, the frontend writes the whole chip as usual, which
  now includes the loaded contents. That's what the player asked for by loading. (mGBA can
  also load a state while leaving the save data alone; see "Open".)

## Tests

Completeness needs two oracles, because snapshots can't be one: a snapshot is a **lossy view**,
so distinct machines can share one, and snapshot equality is necessary but never sufficient.

- **Byte round trip**: `save_state(load_state(bytes)) == bytes`. Proves the encoding is
  deterministic (no hash-ordered collection) and symmetric; catches a field written one way and
  read another.
- **Structural completeness**: every field that affects what the machine does next is reachable
  in `MachineState` (equivalently: the only fields outside it are the enumerated session/host ones).
  This is what catches a *dropped* field — the byte round trip can't, since a missing field
  never reaches the bytes. Checked by the compiler or a test, not by sampling.
- **Behavioral round trip**: save, load into a fresh console with the same ROM and BIOS, run
  both N frames: frames and every snapshot identical. Necessary, and the practical backstop, but
  not the completeness proof. At a few points: mid-line, mid-DMA, while halted, mid-Flash
  command, mid-EEPROM transfer.
- **Evolution**: a state missing a new field loads with that field's default; a state carrying
  an unknown field still loads (the field is ignored); a renamed field's old name still reads
  through `#[serde(alias)]`. Deferred: it needs a field that was actually added, and the schema
  has none yet, so it would only exercise serde.
- **Version guard**: the format version is pinned by a test, and no `MachineState` type sets
  `#[serde(deny_unknown_fields)]` (which would defeat forward compatibility).
- **Refusals**: wrong magic, another version, another ROM, another BIOS, truncated, trailing or
  oversized bytes: each refused, the console unchanged.

## Order of work

1. `MachineState` (the mutable half of `Gba`) — **done**: `HardwareState`, `Save`, and
   `Gba::machine` / `Gba::restore`.
2. Serde derives and the file — **done** (`yagbae-core/src/save.rs`): `MachineState` and
   `StateFile` derive `Serialize`/`Deserialize` through the core's types, and
   `Gba::save_state` / `load_state` stage, verify (magic, version, ROM and BIOS CRCs) and swap.
   Fields added later carry `#[serde(default)]`; none has yet.
3. The verification tests — **done**: the byte round trip, a no-ROM structural check and the
   refusals, including the version guard (`save.rs`, `mod tests`), plus `machine()` /
   `restore()` round trips (`gba/tests.rs`, `mod machine`). Structural completeness is otherwise
   by construction (the embedded `HardwareState`). Evolution is deferred (above).
4. In the headless runner — **done**: `state save` / `state load` in memory via `machine()` /
   `restore` (`Session::slots`). Whole-state files aren't a monitor command yet.
5. In the frontend: **done** — the `SaveState(n)` / `LoadState(n)` actions, files at
   `<rom>.ss<n>` beside the save through the `Store` (`frontend.md`, step 3).

## Open

- Whether loading a state should also be able to **leave the save data alone** (mGBA has a
  flag for it): useful to try something from a state without touching progress.
- ~~A screenshot with the state, for slot previews: in the frontend's file, or in the state.~~
  **Done, in the state**: `StateFile::thumbnail`, a half-size BGR555 `Thumbnail`, **mandatory**
  (format version 2; a version-1 state has none and is refused — a deliberate break). `Gba::save_state`
  captures it, so it takes `&mut` (it catches the PPU up); `Thumbnail::from_state` reads it back
  without loading the machine. The slot grid is `File ▸ Save states…` (`frontend.md`).
- Compression: a state is mostly memory (about 400 KB: 256 KB EWRAM, 96 KB VRAM, the backup);
  CBOR doesn't compress. Measure before adding one.
- Converting older formats and non-additive changes, once states are kept long enough for it to
  matter.
