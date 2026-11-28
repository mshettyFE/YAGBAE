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

Reading unmapped memory returns what the bus last carried, which in practice is the most
recently fetched opcode (GBATEK "Unpredictable Things", reading unused memory). It's a
32-bit latch, updated by every fetch from mapped memory. It lives with the BIOS latch (below) in
`hardware/bus_latch.rs` (`BusLatches`): `Hardware` decides when an access is a fetch or a
protected read, `BusLatches` holds the rules for what's latched:

- **ARM fetch**: the word.
- **THUMB fetch**, by the bus the halfword came over:
    - 16-bit (EWRAM, palette, VRAM, cartridge): the halfword on both halves.
    - 32-bit BIOS and OAM: the whole aligned word around the halfword.
    - IWRAM (32-bit): only the addressed half; the other keeps its old value.

An unmapped read takes the byte lanes its address selects (a byte at `addr & 3`, a halfword
at `addr & 2`); `peek` reads it the same way. Data reads and writes don't update it, nor does a
fetch from unmapped memory. Since the CPU fetches at the start of each instruction, a load
from open bus sees `[$+8]` (ARM) or `[$+4]` (THUMB), as GBATEK describes. Zero at power-on.

Not yet:

- **Unused and write-only IO registers** inside `0x000`–`0x3FF` read as open bus too
  when the whole word is unused or write-only (GBATEK); they're plain `io_fallback` storage
  for now. `0x0400_0400` and up is unmapped, so already open bus.
- **DMA** updates the latch with the values it moves (`dma.md`).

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
- Not yet: DMA reads of the BIOS, which get the same latch (`dma.md`).
