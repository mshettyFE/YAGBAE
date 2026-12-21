# Halt (`HALTCNT`)

The CPU's low-power state: writing `HALTCNT` pauses the CPU until an interrupt is requested,
while the rest of the machine keeps running. The loop's third case, next to "a DMA unit" and
"a CPU instruction": "let time pass". Hardware facts from GBATEK ("GBA System Control", read
from the mGBA-hosted mirror, `mgba-emu.github.io/gbatek`).

## Hardware

Two undocumented bytes sharing the halfword at `0x0400_0300`:

| Address | Register | Access | Bits |
|---|---|---|---|
| `0x300` | `POSTFLG` | R/W | 0: first boot flag (0 first, 1 further); 1–7 unused |
| `0x301` | `HALTCNT` | W | 7: power-down mode (0 Halt, 1 Stop); 0–6 unused |

- **Writing `HALTCNT`** "switches the GBA into battery saving mode", whatever the value's other
  bits. The BIOS writes only that byte, 00h or 80h.
- **Halt**: "the CPU is paused as long as (IE AND IF)=0". Everything else runs: PPU, timers,
  DMA, sound. `IME` and the CPSR's I bit aren't part of the condition, so a request wakes the
  CPU even with interrupts disabled; then it either takes the IRQ (if `IME` and I allow) or
  carries on after the write. (*verify*: GBATEK's GBA text states the condition, not the
  consequence; the BIOS chapter, not read, may say more.) If `IE AND IF` never becomes non-zero,
  the CPU stays paused forever.
- **Stop**: "most of the hardware including sound and video are paused"; the keypad IRQ is
  "intended to terminate" it.
- **`POSTFLG`**: the BIOS sets it to 1 at boot (a later reset then takes the debug vector).
- **Direct writes**: GBATEK recommends the BIOS calls (`SWI 2` Halt, `SWI 3` Stop) "rather than
  writing to this register directly", but names no restriction (the DS's BIOS-only `POSTFLG`
  rule is DS only). So writes from anywhere work.
- **Reads**: `HALTCNT` is write-only. GBATEK: write-only ports read like unused memory (open
  bus). Its word (`0x300`) also holds `POSTFLG`, which is readable, so the word answers and the
  `HALTCNT` half reads 0 (`bus.md`, the IO decoder).

## The device: `SystemControl`

`hardware/system_control.rs`, owner of the halfword at `0x300` (`Owner::SystemControl`):

```rust
pub enum PowerDown { Halt, Stop }

pub(crate) struct SystemControl {
    /// `POSTFLG` bit 0.
    post_boot: bool,
    /// Set by a `HALTCNT` write, cleared when the CPU runs again.
    power_down: Option<PowerDown>,
}
```

- A write with the high byte selected (a byte write to `0x301`, or a halfword / word write
  covering it) powers down; a byte write to `0x300` alone only sets `POSTFLG`.
- `skip_bios` sets `POSTFLG` to 1, as the BIOS leaves it.
- The halt takes effect after the instruction that wrote it: the loop only looks between
  steps. (The DS's I/O map mentions a "NOP delay" after `HALTCNT`; nothing similar for the GBA.)

`Hardware`:

- `halted()`: powered down, and `IE AND IF` is zero (`Interrupts::pending`). Pure, so the loop
  and the breakpoint check can both ask.
- `end_halt()`: clears the power-down. Called by the loop before a CPU step, so a halt that's
  been woken ends there.
- `idle()`: let time pass to the next event. Scheduling: jump to `next_due()` (the PPU always
  has one pending). Polling: one cycle at a time until a `poll` pushes an event. Then the loop
  runs due events as after any step.

## The loop

```rust
if let Some(channel) = dma_step()  { Dma { channel } }   // DMA runs while the CPU is halted
else if halted()                   { idle(); /* no master */ }
else                               { end_halt(); /* the CPU step, as now */ }
run_due_events();
```

On waking, the CPU's step is an ordinary one: `takes_irq` decides between taking the IRQ and
the next instruction, which gives the `IME` / I-bit behaviour above for free.

**Lockups don't hang the emulator**: with nothing to wake it, the loop skips from event to
event, and `run` still stops at each frame's end.

## Debugging

- **A step is one unit of work, an idle one included**: `run(1)` while halted lets time pass to
  the next event.
- **Breakpoints** are checked only when the CPU is about to run: not before DMA units, not while
  halted (as for DMA: the PC doesn't move, so the instruction after the halting write would
  otherwise stop on every idle step).
- **Watchpoints**: an idle step makes no accesses. `Gba::step` says which master ran, or none.
- **Timeline**: an idle step is a CPU step of kind `StepKind::Halted`, at the instruction the
  CPU will run on waking, before the events it lets happen.
- **Snapshot**: `Gba::halted()`.

## Not yet

- ~~**Stop** behaves like Halt for now.~~ Done with the keypad (`keypad.md`, "Stop,
  properly"): nothing runs, `run` returns `Stop::Stopped`, `set_keys` wakes it.
- **BIOS calls.** Most games halt through the BIOS (`VBlankIntrWait`, `IntrWait`, `Halt`).
  With a BIOS loaded (`Gba::with_bios`, `bios.md`) those run the BIOS's code, which halts
  through `HALTCNT`; tested with the open-source BIOS's `swi 2`. With `Gba::new` (no BIOS) an
  `swi` still lands on zeros.
- `0x0400_0410`: the BIOS writes 0FFh there; purpose unknown (GBATEK: "probably just another bug
  in the BIOS"). Plain storage.

## Tests

`Gba` programs (`strb` to `0x0400_0301`, then counting in r2), in both timing modes where time
matters:

- Halting: no instruction runs until `IE AND IF`; time jumps to the waking event.
- With `IME` = 0: wakes, carries on after the write, no IRQ taken. With `IME` = 1 and I clear:
  the IRQ is taken.
- Nothing to wake it: stays halted across frames; `run_frame` still returns.
- A `POSTFLG` byte write doesn't halt, and reads back; `skip_bios` leaves it 1.
- An HBlank DMA runs while halted.
- A breakpoint after the halting write stops once, when the CPU wakes.
- `run(1)` while halted is one idle step, to the next event.
- The timeline records idle steps.
- Equivalence: the same program halted and woken by a timer gives the same timeline in both
  timing modes.

## Order of work

All at once (small): the device and dispatch, `Hardware`'s `halted` / `end_halt` / `idle`, the
loop and the debugging rules, the tests.
