# WAITCNT

`WAITCNT` (IO offset `0x204`) configures the GamePak wait states. Both the register and
access pricing live in one type, `WaitStates` (`hardware/waitstates.rs`). Routing the register access is
`io_dispatch.md`.

## The register (GBATEK "WAITCNT")

| Bits  | Field                          | Values (wait states) |
|-------|--------------------------------|----------------------|
| 0–1   | save memory                    | 4, 3, 2, 8           |
| 2–3   | ROM window 0, non-sequential   | 4, 3, 2, 8           |
| 4     | ROM window 0, sequential       | 2, 1                 |
| 5–6   | ROM window 1, non-sequential   | 4, 3, 2, 8           |
| 7     | ROM window 1, sequential       | 4, 1                 |
| 8–9   | ROM window 2, non-sequential   | 4, 3, 2, 8           |
| 10    | ROM window 2, sequential       | 8, 1                 |
| 11–12 | PHI terminal output            | (not timing)         |
| 13    | unused                         |                      |
| 14    | GamePak prefetch buffer enable | (not modelled yet)   |
| 15    | GamePak type (read-only)       | 0 for a GBA cartridge |

## Storage: the raw register

Games read `WAITCNT` back (the usual startup code reads it, ORs in bits, writes it back), so
bits that don't affect timing must survive. The type
stores the register as written, and pricing reads the fields it needs out of it:

```rust
struct WaitStates { register: u16 }

impl WaitStates {
    fn read(&self) -> u16;                          // the register
    fn write(&mut self, value: u16, mask: ByteMask); // merge bytes, keep bit 15
    fn cost(&self, mapping: &Mapping, addr: u32, size: Size, access: Access) -> u32;
}
```

- **Dispatch**: `WAITCNT => self.wait_states.write(value, mask)`, the same shape as
  `Interrupts`. The memory path calls `self.wait_states.cost(...)`.
- **Byte writes** merge into `register` with the mask, as for `IE`. Bit 15 keeps its value
  (0) whatever is written.

## Tests

- Reset costs for every region and size; reset ROM costs per window; the 128 KB rule.
- Every field, through `cost`: save memory and each window's non-sequential field over all
  four values; each window's sequential bit both ways; fields don't affect each other.
- `0x4317`, the setting most commercial games write: ROM window 0 at "3/1" (4-cycle
  non-sequential, 2-cycle sequential halfword accesses), save memory at 8 wait states.
- The register: reads back what was written, including the non-timing bits (11–12, 14);
  byte writes merge; bit 15 is read-only.
