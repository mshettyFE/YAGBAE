# Bus Design 

Doing this first because all other devices hook into this, so want to nail the API here.

The bus is not memory, it is the routing of signals from different devices to each other.

On the GBA only the  CPU and DMA need full r/w access across large chunks of address space.

Have each device manage its own memory/registers. Provide API to probe these values. Have bus map absolute address onto these APIs. 

There should be a side-effect free API which a debugger can access. Use free functions for each case to make JIT easier to do later.

Trait has free functions for:
    - 8/16/32 bit access 
    - read/write
    - seq/non-seq 
    - internal_cycles: for when the CPU doesnt access memory 
  

## Fetches vs data reads

`fetch16` / `fetch32` are reads the CPU makes for instructions. They default to the plain reads,
so a test bus needn't care; `Hardware` overrides them, because some behaviour depends on what
the bus last carried as code: open bus and BIOS read protection (below), and later the GamePak
prefetch buffer. The profiler and watchpoints also tell the two apart.

## Open bus

The bus is 32 data lines shared by every device. A read drives the lines the addressed device
has; lines it doesn't drive keep their last level (bus capacitance with weak keepers) long
enough for the next access to sample. "Open bus" is therefore not a value but **one held level
per line**: a read of an address no device drives returns the held lines, through the lanes the
address selects (a byte at `addr & 3`, a halfword at `addr & 2`); `peek` reads it the same way.

So the latch is 32 bits, and an access updates it by the lines it drives:
`lines = merge_bits(lines, driven, mask)`. What an access drives is a property of its size and
the device:

- **Word access** (any device): all 32 lines. A 16-bit device takes two cycles and an 8-bit one
  four, but the controller ends with the whole word on the lines.
- **Halfword access**:
    - IWRAM (32-bit, byte-addressable): only the addressed 16 lines; the other half holds its
      old level.
    - BIOS and OAM (32-bit, word-granular): the whole aligned word, even though a halfword was
      asked for.
    - 16-bit devices (EWRAM, palette, VRAM, cartridge): the halfword on **both** halves: the
      16-bit data can't lane-select, and the bridge fans it out.
- **Byte access**: the addressed byte lane. For a 16-bit device the bridge may drive the whole
  halfword (as a byte write does); *verify*.

The rules live in `hardware/bus_latch.rs` (`BusLatches`), with the BIOS latch: `Hardware`
decides whether an access drives and what, `BusLatches` holds the lines.

### Why a load from open bus sees `[$+8]` / `[$+4]`

It is not a rule of the latch; the CPU fetches ahead. `step` fetches the opcode at `pc()` (this
instruction + 8 ARM, + 4 THUMB) *before* executing, so by the time a load's data access runs the
lines already carry that fetch. That is GBATEK's "reading unused memory returns the last
opcode," and it falls out of the pipeline. A data access with no fetch after it — the second
and later registers of an `LDM`, or anything while the CPU is halted for DMA — carries that data
instead. GBATEK's "Reading from Unused Memory" says the same: the THUMB latch's other half is
usually `[$+2]`, "unless the previous opcode's prefetch was overwritten; that can happen if the
previous opcode was itself an LDR opcode, ie. if it was itself reading data (`OldLO=LSW(data),
OldHI=MSW(data)`). Theoretically, this might also change if a DMA transfer occurs." So reads and
DMA moves drive the lines: `read_as` latches fetches and word/halfword data reads (DMA goes
through the same path), leaving byte reads out for now — which lines a byte read drives isn't
pinned (*verify*).

Writes drive the lines with the stored value as a read does, then a following fetch overwrites
them; whether a fetch-free window exposes one is unconfirmed, so writes aren't modelled.

Zero at power-on.

### IO is a decoder, not a float

GBATEK ("Reading from Unused or Write-Only I/O Ports") says:

> Works like above Unused Memory when the entire 32bit memory fragment is Unused (eg. 0E0h)
> and/or Write-Only (eg. DMA0SAD). And otherwise, returns zero if the lower 16bit fragment is
> readable (eg. 04Ch=MOSAIC, 04Eh=NOTUSED/ZERO).

Read as a per-word rule, the IO block doesn't float per line; it answers per **32-bit word**:

- a word holding at least one readable register: the block drives the readable half and drives
  the unreadable half to **0** (the register file's default output);
- a word holding no readable register: the block doesn't answer, and the read is ordinary open
  bus.

But the quoted rule is both self-contradictory and too narrow, which is why `0x04C` stays
`*verify*`:

- **The example contradicts the rule.** `0x04C` is `MOSAIC` (write-only) beside unused `0x04E`,
  so the whole word is write-only/unused and the rule says open bus — yet the example labels
  `0x04E` **zero**.
- **"returns zero if the *lower* 16bit fragment is readable"** doesn't cover the DMA-count word
  (`0x0B8`: lower `CNT_L` write-only, upper `CNT_H` readable); emulators treat any readable half
  as making the other read 0.

**Chosen policy**: a word answers iff it has a *readable* half, so a wholly write-only word
(`DMA0SAD`, and `0x04C`) floats and `DMA0CNT_LO` reads 0. `hardware/io.rs` implements it: each
device reports a halfword's readability (`readable`), and `io_read` returns the latch for a word
no half of which drives. `0x0400_0400` and up is unmapped, so already open bus.

Not yet:

- **Byte data reads** driving the lines: a word or halfword data read latches (as a fetch of
  that width and device would), but which lines a byte read drives isn't pinned, so `read_as`
  leaves bytes out (*verify*).

## BIOS read protection

Programs can read the BIOS only while running it (GBATEK "BIOS Memory"). Otherwise a data read
of the BIOS returns the last word fetched *from* the BIOS: a second latch, fed by the same
fetch path.

- **In the BIOS** means the CPU's last fetch was from it. The fetch is `$+8` / `$+4`, so this
  is "PC is in the BIOS" except within an instruction or two of its end, where no code is.
- **The latch** is the aligned word around each BIOS fetch (the BIOS bus is 32 bits, so a
  THUMB fetch carries both halves). Data reads don't change it. A protected read takes its
  lanes as an open-bus read does, and costs what a real BIOS read costs.
- **Initial value**: zero at power-on (the CPU's reset fetch from `0x0000_0000` sets it
  anyway). A skip-BIOS start sets `0xE129_F000`, the opcode at `[0x00DC + 8]` the real BIOS
  leaves latched when it jumps to the cartridge; GBATEK lists the other values a game may see
  later (after an IRQ, after a SWI), which come for free once the BIOS runs.
- **`peek` is unprotected**: protection is against programs, and a debugger wants the BIOS.
- A **DMA read** of the BIOS goes through the same read path, so it gets the latch too (and
  doesn't drive the lines: the ROM isn't enabled).
