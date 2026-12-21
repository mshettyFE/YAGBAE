# IO Register Dispatch

How accesses to the IO block (`0x0400_0000..0x0400_0400`) reach the device that owns each
register. The rest of the system machinery is in `system.md`.

## Where devices live

Devices are direct fields of `Hardware` (the flat "struct of structs" in `meta.md`), not
grouped under an `Io` struct:

```rust
struct Hardware {
    /* memories */,
    interrupts: Interrupts,
    ppu: Ppu,
    wait_states: WaitStates,
    scheduler: Scheduler,
}
```

Why do this? IO registers are a device's *interface*, not where the device lives, and register side
effects often reach past the owning device:

- `WAITCNT` changes the wait states the memory path prices accesses with.
- Timer control reschedules the timer's overflow: needs the scheduler.
- `DMAxCNT` can start an immediate DMA: needs the scheduler (and later the memory path).
- `DISPSTAT` belongs to the PPU, whose rendering will read VRAM, palette and OAM (`Hardware`
  memories).

Hence, to keep the borrow checker happy, shove new IO into Hardware struct.

## The access path

`Target::Io` accesses go to:

```rust
fn io_read16(&mut self, offset: u32) -> u16;
fn io_write16(&mut self, offset: u32, value: u16, mask: ByteMask);  // bytes being written
```

- **Halfword granularity**, because the registers are 16-bit. A word access is two halfword
  accesses (low then high). A byte read takes one byte of the halfword.
- **Byte writes carry a mask** (`ByteMask::Low` / `High`; whole halfwords `Both`) instead of
  read-modify-write: some registers react to the write itself (`IF` acknowledges written 1
  bits; DMA/timer control start things), so writing back the unchanged byte would be wrong.
  An enum, not a `u16`, because only those three values make sense.
- **Due events run first**, before any IO access, so reads see up-to-date device state (a
  sync point; see `scheduler.md`).

## Dispatch: a `match`

```rust
fn io_write16(&mut self, offset: u32, value: u16, mask: ByteMask) {
    match offset {
        DISPCNT | DISPSTAT | VCOUNT => self.ppu.write(offset, value, mask),
        IE | IF | IME => self.interrupts.write(offset, value, mask),
        WAITCNT => self.wait_states.write(value, mask),
        _ => {} // unused: no device owns it, so writes go nowhere
    }
}
```

- **Unused offsets**: no device owns them, so writes go nowhere and reads fall to the IO
  decoder (`bus.md`): a 32-bit word with no readable half is open bus, and inside a word that
  has one, the unused half reads 0.

## `WAITCNT`

Owned by `WaitStates`, which stores the raw register and prices accesses from it:
`waitcnt.md`.

## Initial owners

| Offset | Register | Owner |
|---|---|---|
| `0x000` | `DISPCNT` | `Ppu` (stored; used by rendering later) |
| `0x004` | `DISPSTAT` | `Ppu` |
| `0x006` | `VCOUNT` (read-only) | `Ppu` |
| `0x0B0`–`0x0DF` | DMA0–3 `SAD`, `DAD`, `CNT_L` (write-only), `CNT_H` | `Dma` |
| `0x200` | `IE` | `Interrupts` |
| `0x202` | `IF` (write 1 to acknowledge) | `Interrupts` |
| `0x204` | `WAITCNT` | `WaitStates` |
| `0x208` | `IME` | `Interrupts` |
