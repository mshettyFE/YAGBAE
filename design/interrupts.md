# Interrupts

Where interrupt requests are stored, how the CPU's IRQ line is derived from them, and how
devices raise them. The rest of the system machinery is in `system.md`; the CPU side (taking
the IRQ at an instruction boundary, the CPSR I bit, exception entry) is already done in
`cpu.rs`.

## Who does what

```text
Scheduler  ──when──▶  Device  ──request(irq)──▶  Interrupts  ──irq_line()──▶  CPU
(time)               (PPU, timers,               (IE / IF / IME:            (takes it at the
                      DMA, keypad)               storage + the line)         next boundary)
```

- **Scheduler**: when device work happens. Knows nothing about interrupts.
- **Devices**: generate interrupts, as a side effect of their own work (the PPU entering
  VBlank with the `DISPSTAT` enable set). The device decides *whether*.
- **`Interrupts`**: stores the requests and derives the line. Knows nothing about time.
- **CPU**: consumes the line in `step(bus, irq)`, with its own I bit.

## The registers (GBATEK "Interrupt Control")

| Offset | Register | Behavior |
|---|---|---|
| `0x200` | `IE`, interrupt enable | read/write |
| `0x202` | `IF`, request flags | set by hardware; a write **clears** the bits written as 1 |
| `0x208` | `IME`, master enable | only bit 0 does anything |

`IE` / `IF` bits: 0 VBlank, 1 HBlank, 2 VCount match, 3–6 Timers 0–3, 7 Serial, 8–11 DMA 0–3,
12 Keypad, 13 GamePak, 14–15 unused.

## Storage

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interrupts { enable: InterruptSet, flags: InterruptSet, master: bool }

/// Discriminant = bit in IE / IF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Irq { VBlank = 0, HBlank, VCount, Timer0, Timer1, Timer2, Timer3,
               Serial, Dma0, Dma1, Dma2, Dma3, Keypad, GamePak }

impl Interrupts {
    pub fn request(&mut self, irq: Irq);      // flags.insert(irq)
    pub fn pending(&self) -> bool;            // enable ∩ flags non-empty
    pub fn irq_line(&self) -> bool;           // IME && pending()
    pub fn read(&self, offset: u32) -> u16;   // IE / IF / IME, for IO dispatch
    pub fn write(&mut self, offset: u32, value: u16, mask: ByteMask);
}
```

- **`Irq` discriminants are the bit numbers**, so `1 << irq as u16` is the bit and the enum
  can't drift from the register layout. 
- **`IE` and `IF` are sets** of sources (`InterruptSet`, a `u16` in the registers' layout):
  `insert` to request, `remove_all` to acknowledge, `intersection` for what's pending, `iter`
  to list sources. Built from a raw value it keeps every bit, so `IE`'s bits 14–15 (no source;
  hardware behaviour unverified) round-trip, while `iter` / `contains` only see sources.
  `InterruptSet` is `BitSet<Interrupt>` (`bitset.rs`): a generic set over any enum implementing
  `Member` (its members in bit order), shared with the keypad's `Keys`.
- **`pending()` and `irq_line()` are separate**: halt (later) wakes on `IE & IF` *regardless
  of `IME`*; the CPU's IRQ input also needs `IME`.
- **Writes use the IO dispatch's byte mask** (`io_dispatch.md`):
    - `IE`: `mask.merge(enable, value)`, then back into a set.
    - `IF`: `flags.remove_all(value & mask)`, so acknowledging clears only bits written as 1, and a
      byte write leaves the other byte's flags alone. Why the mask is passed in rather than
      read-modify-write.
    - `IME`: only bit 0 stored.
- **Unused bits**: `IF` can only hold valid bits (only `request` sets bits). `IE` bits 14–15
  are stored as written; whether hardware keeps them is unverified.

## Latching

`IF` is a latch, not a pulse:

- A request sets a bit that stays set until software acknowledges it. The line is a *level*
  computed from stored state, so nothing can be missed.
- **During DMA**: the CPU isn't stepping, so nobody looks at the line; the request waits in
  `IF` and the CPU takes it at its first step after the DMA. 
- **Repeats collapse**: a second request before acknowledgement sets an already-set bit; the
  handler runs once.
- **Masking postpones**: with the CPU's I bit or `IME` off, or the `IE` bit clear, the request
  waits in `IF` and becomes visible the moment it's enabled.

## How devices reach it

`Hardware` is one struct of devices, so a device's method can't reach a sibling field (the
borrow checker won't split `self`). Producers get the consumers passed in, as `Signals`
(`hardware/clocked.rs`), built by splitting `Hardware`'s borrows:

```rust
let Hardware { ppu, interrupts, .. } = self;
ppu.on_event(event, &mut Signals { interrupts /* later: DMA triggers */ });
```

Handlers call `signals.interrupts.request(irq)`. One `Signals` type for every producer (the
`Clocked` trait needs one signature), so any producer can signal any consumer; signals only
ever reach consumers, never other producers or memory. Details in `scheduler.md`, "The
`Clocked` trait".

## Not yet

- **The IRQ vector without a BIOS**: an IRQ jumps to `0x18`, inside the BIOS. Skip-BIOS with
  no BIOS image means zeros there. The real BIOS handler saves registers and jumps to the
  game's handler at `[0x0300_7FFC]`. The test ROMs never enable interrupts, so this doesn't
  block them, but any game using interrupts needs a real BIOS image or a small built-in stub
  doing that job.
- **IRQ latency**: hardware has a short delay between `IF` being set and the CPU seeing it;
  not modelled.

## Tests

- `request` sets the right bit for every `Irq`.
- `irq_line` over all `IME` x `IE` x `IF` combinations; `pending` ignores `IME`.
- `IF` writes clear only bits written as 1, including byte writes leaving the other byte
  alone; `IE` byte writes merge; `IME` keeps only bit 0.
- A request already pending collapses into the existing bit.
