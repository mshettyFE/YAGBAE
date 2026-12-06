# Keypad

The ten buttons, as the program sees them (`KEYINPUT`), and the keypad interrupt (`KEYCNT`),
which is what ends Stop mode. A consumer: it changes only when the host presses or releases a
key, or the program writes `KEYCNT`; nothing happens to it with time, so it has no events.
Hardware facts from GBATEK ("GBA Keypad Input", read from the mGBA-hosted mirror,
`mgba-emu.github.io/gbatek`).

## Hardware

| Offset | Register | Access | Bits |
|---|---|---|---|
| `0x130` | `KEYINPUT` | R | 0 A, 1 B, 2 Select, 3 Start, 4 Right, 5 Left, 6 Up, 7 Down, 8 R, 9 L: "0=Pressed, 1=Released". 10–15 not used |
| `0x132` | `KEYCNT` | R/W | 0–9 the keys to watch ("0=Ignore, 1=Select"), same order; 10–13 not used; 14 IRQ enable; 15 condition (0 OR, 1 AND) |

- **The interrupt** (`IE` / `IF` bit 12, `Keypad`): with OR, "requested when at least one of the
  selected buttons is pressed"; with AND, "when ALL of the selected buttons are pressed".
- GBATEK: it's "intended to terminate the very-low-power Stop mode, it is not suitable for
  processing normal user input": games read `KEYINPUT` once a frame (in their VBlank handler)
  instead.
- **Stop** (`HALTCNT` bit 7, `halt.md`): "most of the hardware including sound and video are
  paused". The keypad IRQ is the wake-up GBATEK names (Game Pak and serial IRQs, often cited
  by emulators, aren't in the text read).

Not in GBATEK, so *verify*:

- **Edge or level.** Whether the IRQ is requested once when the condition becomes true, or keeps
  being requested while it holds (so acknowledging `IF` with the keys still down requests it
  again at once).
- **A `KEYCNT` write** that makes the condition true with the keys already held: requested?
- **AND with no keys selected**: vacuously true (an IRQ as soon as it's enabled), or never.
- **Opposite directions** (Left + Right, Up + Down): impossible on the d-pad; GBATEK doesn't say
  what games make of it.

## The device: `Keypad`

`hardware/keypad.rs`, owner of `0x130` and `0x132` (`Owner::Keypad`):

```rust
pub enum Button { A, B, Select, Start, Right, Left, Up, Down, R, L }   // discriminant = bit
pub struct Keys(u16);                                                 // a set of keys, bit n = key n

pub(crate) struct Keypad {
    /// Held down, as the host last said.
    pressed: Keys,
    /// `KEYCNT`, bits 0–9, 14, 15.
    control: u16,
}

impl Keypad {
    pub fn read(&self, offset: u32) -> u16;                                       // KEYINPUT: !pressed, bits 0–9
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask, interrupts: &mut Interrupts);
    pub fn set_pressed(&mut self, keys: Keys, interrupts: &mut Interrupts);
}
```

- **The IRQ is checked when something changes**: on `set_pressed` and on `KEYCNT` writes
  (`scheduler.md`'s consumer table already says so). It's requested when the change makes the
  condition go from false to true (`Keypad::change`), not whenever it holds afterwards: a
  frontend sets the keys every frame, so "holds" would re-request each frame while a key is
  held. So holding a key requests once, and a `KEYCNT` write that finds the keys already held
  requests (it turns the condition on), but rewriting the same `KEYCNT` doesn't. Choices,
  *verify*. AND with no keys selected never requests (avoids an IRQ on enabling with an empty
  selection), *verify*.
- **`KEYINPUT` writes are ignored**; `KEYCNT` bits 10–13 aren't stored.
- **Opposite directions** are passed through as the host gives them. Filtering (a frontend
  option) belongs to the frontend, not the core.
- **The set type**: `interrupts.md` planned a generic `BitSet<E>` "when a second set-shaped
  register (the keypad) arrives". The options:
  1. a generic `BitSet<E>` (hand-written, `E` = `Interrupt` or `Button`), with `InterruptSet`
     becoming `BitSet<Interrupt>`. One implementation; keeps raw bits (IE's 14–15) as now.
  2. the `enumset` crate. Less code, but it's a dependency in a core that has none, and it
     doesn't keep bits outside the enum (IE's 14–15).
  3. a second specific type, `Keys`, beside `InterruptSet`. Duplicates ~40 lines.

  **Chosen: 1.** `bitset.rs`: `BitSet<E: Member>` over a `u16`, `Member` giving `ALL` (in bit
  order) and `position`; `InterruptSet` is now `BitSet<Interrupt>`, behaviour unchanged. `Keys`
  will be `BitSet<Button>`.

## The host side

- `Gba::set_keys(keys: Keys)`: the keys held from now on. Called between `run`s (a frontend: once
  per frame, before `run_frame`). Takes effect at the current time, which is a sync point, so a
  resulting IRQ is seen by the next step. Deterministic: the same inputs at the same cycle counts
  replay exactly (for movies / rewind later).
- `Keys` is public (in `state`, with `Button`), with `Keys::from_keys(&[Button])` or similar for
  building sets.
- The frontend has no window yet; mapping host keys to `Button` comes with it.

## Stop, properly

With a keypad IRQ, Stop can stop being "Halt":

- **While stopped, nothing runs**: no CPU, no PPU, no timers, no sound, no DMA. Time doesn't
  pass (the clock is off): `run` returns at once with a new stop reason, `Stop::Stopped`, and
  `run_frame` returns too (otherwise it would wait forever for a frame that never comes).
- **Waking**: only something from outside can make `IE AND IF` non-zero, so only `set_keys` can
  wake it (a keypad IRQ, if enabled). Then the CPU runs again as after a halt: the IRQ is taken
  if `IME` and the I bit allow, else it carries on after the write.
- Game Pak and serial wake-ups: not modelled (neither device exists).
- Snapshot: `Gba::halted()` becomes `Gba::power_down() -> Option<PowerDown>`, or a
  `stopped()` beside it. **Chosen: `stopped()` beside it**; `halted()` now means Halt only.
- **How**: `Hardware::stopped()` is `halted()`'s twin (powered down to Stop, and `IE AND IF`
  zero). `run` checks it before each step, so it returns `Stop::Stopped` at once, the
  breakpoint check, DMA and events never get a look in. The test-ROM runner treats it as a
  failure (no input there to wake it).

## Debugging

- **Snapshot**: `Gba::keypad_state() -> KeypadState`: held keys, `KEYINPUT` as read, `KEYCNT`
  decoded (watched keys, IRQ enable, condition), whether the condition holds now.
- **Timeline**: an input change is its own entry, `TimelineKind::Input(Keys)` (the keys held
  from then on), in its own ring, so a trace shows when each press arrived. Recorded only on a
  change (a frontend repeats the same keys every frame). See `debugging.md`, "Input entries".
- `KEYINPUT` reads already show in the IO ring and the profile, as for any register.

## Tests

- `KEYINPUT`: all released at power-on (`0x03FF`); pressed keys read 0; writes ignored.
- `KEYCNT`: read-back of bits 0–9, 14, 15.
- IRQ, OR: pressing a selected key requests it; an unselected key doesn't; disabled (bit 14 off)
  doesn't.
- IRQ, AND: only when all selected keys are held; one missing doesn't.
- Holding: no second request while held (after acknowledging); releasing and pressing again
  requests again.
- `KEYCNT` written with the keys already held: requested (the choice above); rewritten
  unchanged: not.
- AND (and OR) watching no keys: never.
- `Gba`: a program halted with the keypad IRQ enabled wakes on `set_keys` (and stays halted on
  a key it doesn't watch).
- Stop: `run` returns `Stop::Stopped` without time passing (cycles unchanged, no PPU events);
  `run_frame` returns; `set_keys` with the watched key wakes it and the program carries on.

## Order of work

1. The set type (if option 1: `BitSet<E>`, `InterruptSet` moved onto it, no behaviour change).
   **Done.**
2. `Keypad`, registers and dispatch, `Button` / `Keys`, `Gba::set_keys`; register tests.
   **Done.** `Button` and `Keys` (`BitSet<Button>`) are public, re-exported from `state`.
3. The IRQ: condition, checking on changes; tests; halted-program wake test. **Done.**
   `Keypad::condition` and `change` (false to true requests); `write` and `set_pressed` take
   `&mut Interrupts`.
4. Stop: nothing runs, `Stop::Stopped`, waking by key; tests. `halt.md` updated. **Done.**
5. `KeypadState`; optionally `TimelineKind::Input`. **Done**, both: `Gba::keypad_state()`, and
   an `input` ring (`TimelineCapacity::input`, default 1024).
