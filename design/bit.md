# Bit manipulation

The bit-twiddling idioms in the core, and where each shows up. Candidates for `bits.rs`
(crate level, shared by the CPU and the hardware), which so far holds `merge_bits`.

Line numbers are as of writing; they drift.

## Merge under a mask (done: `bits::merge_bits`)

`value` over `old` in the selected bits, `old` elsewhere.

- `io.rs`: `ByteMask::merge` / `merge_writable`, used by every IO register write (`IE`,
  `DISPSTAT`, `WAITCNT`, DMA `CNT_L` / `CNT_H`, the fallback storage).
- `dma.rs`: `merge_half`, a byte mask moved to one half of a 32-bit register.
- `psr_transfer.rs`: `msr`'s field mask over the PSR.

## Bit field extraction (done: `bits::{bit, bits}`, `field::Field`)

Bits `hi..=lo` shifted down; a single bit as a bool; `Field` names a field once
(`Field::new(lo, width)`, `.get`, `.flag`, and `.put` / `.put_flag` for the encoder). Moved out
of the CPU decoder so the hardware can use them.

- `decoder.rs`: every opcode field (`A_IMM24`, `T_RD`, ...), as before.
- `waitstates.rs`: the ROM windows' fields are `Field<u16>`s, the save field is `SRAM`; the
  private `field(lo, width)` is gone.

`Field` has its own module, `field.rs`: it's a type for naming register layouts, built on the
`bits` functions rather than one of them. `Field<T = u32>` is generic over the register's width: `Field<u16>` for 16-bit IO registers,
plain `Field` (`u32`) for opcodes and word registers. The width is checked when the field is
defined (`lo + width` must fit `T`), and `get` / `put` take and return a `T`, so a field can't
be applied to a register of another size. Same speed as the `u32`-only version (`thumb.gba`,
600 frames: ~320 ms vs ~345 ms).
- `dma.rs`: `START_TIMING`, bits 12–13 of `CNT_H`.
- `hardware.rs`: the ROM's out-of-bounds value, `bits(offset, 16, 1)`.
- `trace.rs`: the T bit, `bit(cpsr, 5)`.

## Sign extension (done: `bits::sign_extend`)

The low `width` bits as a two's-complement `i32`. Moved with the field helpers.

- `decoder.rs`: branch offsets (THUMB conditional / unconditional / `BL`, ARM `B` / `BL`).
- `transfer.rs:69–73`: `as i8 as i32 as u32` / `as i16 as i32 as u32` for signed loads.
  Idiomatic casts; fine as they are.

## Repeating a narrow value across a wider one (done: `bits::{repeat_byte, repeat_half}`)

A byte or halfword copied into every lane; was a magic multiplier at each site.

- `bus_latch.rs`: `repeat_half(opcode as u16)`, a THUMB fetch on a 16-bit bus (both halves).
- `hardware.rs`: `repeat_byte(..)`, the save memory's 8-bit bus (the byte in every lane).
- `hardware.rs`: `repeat_byte(..) as u16`, a byte write to palette / VRAM (both bytes).

## Byte lanes (done: `bits::lane`)

The part of a value an address selects, little-endian: `lane::<N, C>(value, addr)` takes the
`N`-sized lane of a `C`-sized `value` at `addr`, forced down to `N`'s alignment. `C` is the
value's own type, so `lane` masks the address to the bits inside it; callers pass the full
address.

- `bus_latch.rs`: open bus and the BIOS latch (was its private `lanes`).
- `io.rs`: a byte read of a halfword register, `lane::<u8, _>(half, offset)`.
- `hardware.rs`: the byte a wide write to save memory stores; the byte of the ROM's
  out-of-bounds halfword; byte `i` in the little-endian store loop.

## Alignment (done: `bits::align`)

An address forced down to a multiple of the access size: `align(addr, size)`. Takes a `Size`,
not a type, so generic code passes `T::SIZE` and code with a runtime size (`trace_io`) passes
that.

- `hardware.rs`: the access path (`align(addr, T::SIZE)`, was its private `align<T>`), the IO
  trace's offset, the missing-hardware view's first register, a video byte write's halfword.
- `io.rs`: the halfword register a byte access belongs to (`implemented`, `io_read`,
  `io_write`).
- `bits.rs`: `lane`'s alignment to the result width.
- Tests: `bus/test_bus.rs`'s peeks and pokes; `cpu/thumb_arm_equivalence.rs`'s code check.
- Not alignment, though it reads the same: `branch.rs:32`, `target & !1` clears the THUMB bit.

## Iterating set bits (done: `bits::one_positions`)

The positions of a mask's set bits, lowest first; visits only the set bits
(`trailing_zeros`, then clear the lowest).

- `block_transfer.rs`: the registers in an `ldm` / `stm` list, in transfer order.
- `disassembler.rs`: the same list, for printing (`register_list`).
- `psr_transfer.rs`: `msr`'s field mask bits, turned into byte masks (`byte_mask`).
- Left as is: `disassembler.rs`'s `msr_fields`, which filters a table of `(bit, letter)` in
  `fsxc` order (highest first), so it isn't a walk over the set bits.
- `block_transfer.rs`: `count_ones` for the list's length (std; fine).

## A bool as a bit (left as is)

`if set { bit } else { 0 }`, as identical closures.

- `psr.rs:91`: packing the CPSR's flags.
- `ppu.rs:100`: packing `DISPSTAT`'s flags.

Tried as `bits::bit_if(set, bit)` and removed: two one-line callers, and it duplicates
`Field::put_flag`. It exists only because these flags are masks (`1 << n`) rather than
`Field`s. The direction instead: single-bit flags as `Field::bit(n)`, checked with `.flag(v)`
and packed with `.put_flag(set)`, when those registers are next touched (DMA's `CNT_H` bits
first). `Field<u16>` covers the 16-bit registers.

## Rotation (done: `RotatedImmediate::rotated`, `transfer::rotate_misaligned`)

`rotate_right` is std; what was duplicated is what the rotation means. Both are CPU behaviour,
so they live with the CPU, not in `bits.rs`.

- `instruction.rs`: `RotatedImmediate::rotated()`, `value` rotated right by `2 * rotate`.
  Used by the shifter (`shifter.rs`, with its carry-out), the disassembler and its round-trip
  tests. The disassembler's own copy (`rotated`) is gone.
- `transfer.rs`: `rotate_misaligned(value, addr)`, a misaligned load's result: the aligned
  word (or halfword) rotated right by 8 per byte of misalignment. Generic over the loaded
  width, so `LDR`, `LDRH` and `SWP` share it.
- Left as is: `shifter.rs`'s `ROR` (a shift type, not a duplicate).

## The sign bit

`value >> 31 != 0` for the N flag and carries; idiomatic, and if anything a `Flags` helper
rather than a bit one.

- `alu.rs:25`, `:34`, `:35`; `multiply.rs:45`; `shifter.rs:45`.
- `condition.rs:58`: unpacking N, Z, C, V from a nibble.

## Bytes as bits (done: `u8::BITS`)

`8 * n` where `n` counts bytes (a lane, a misalignment, a PSR byte) is written
`u8::BITS * n`, so the line says what the 8 is. No helper: a conversion function would only
rename the multiplication.

- `bits.rs` (`lane`), `transfer.rs` (`rotate_misaligned`), `psr_transfer.rs` (`byte_mask`).
- Not a byte conversion: `instruction.rs`'s `2 * rotate`, the ARM encoding counting the
  rotation in 2-bit steps; documented on the field.
