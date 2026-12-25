# GBA Emulator Components

First-pass inventory of the components that need to be built.

## CPU

- **ARM7TDMI core**
  - Register file with mode banking (User/FIQ/IRQ/SVC/ABT/UND/SYS), CPSR/SPSRs
  - ARM (32-bit) instruction decoder + executor
  - THUMB (16-bit) instruction decoder + executor
  - Barrel shifter, ALU flag logic
  - Pipeline/prefetch model (3-stage; affects PC-relative behavior and cycle counts)
  - Exception entry/return (IRQ, SWI, undefined, reset)

## Memory / Bus

- **Bus / MMU**: address decode to regions; 8/16/32-bit reads/writes, misalignment, mirroring, open-bus behavior
- **Wait-state / timing model**: WAITCNT, sequential vs. non-sequential access, GamePak prefetch buffer
- **Memory regions**
  - BIOS ROM (16 KB, read-protection)
  - EWRAM (256 KB)
  - IWRAM (32 KB)
  - IO registers (`0x0400_0000`)
  - Palette RAM (1 KB)
  - VRAM (96 KB)
  - OAM (1 KB)
  - GamePak ROM (up to 32 MB)

## Cartridge

- ROM loader + header parsing
- Save type detection
- Save backends: SRAM, Flash (64K/128K, bank switching), EEPROM (512B/8KB, serial via DMA)
- *(Optional)* RTC (GPIO) — Pokémon, etc.

## PPU (Graphics)

- Timing: scanline/dot counter, HBlank/VBlank, VCOUNT match
- Tile modes 0–2 (regular + affine backgrounds)
- Bitmap modes 3–5
- Sprite (OBJ) renderer: regular + affine, priority, OBJ window
- Windows (WIN0, WIN1, OBJ, outside)
- Color effects: alpha blending, brightness up/down
- Mosaic
- Compositor / layer priority merging

## APU (Sound)

- PSG channels 1–4 (GB legacy: square w/ sweep, square, wave, noise)
- Direct Sound FIFO A/B (driven by timers + DMA)
- Mixer, volume control, SOUNDBIAS
- Resampler → host audio output

## DMA

- 4 channels with differing capabilities (DMA3 can access GamePak; DMA1/2 serve sound FIFOs)
- Start triggers: immediate, VBlank, HBlank, special (FIFO / video capture)

## Timers

- 4 timers: prescaler, cascade (count-up) mode, overflow IRQ
- Overflow signals feed sound FIFOs

## Interrupts / System Control

- Interrupt controller (IE, IF, IME)
- HALTCNT / halt & stop states
- POSTFLG and misc system registers

## Input

- Keypad: KEYINPUT, KEYCNT (keypad interrupt)

## Serial *(optional, defer)*

- SIO / link cable — stub early, some games poll it

## Scheduler / Timing Core

- Event scheduler (priority queue of timestamped events: HBlank, timer overflow, DMA start, APU sample) instead of ticking every component every cycle
- Global cycle counter advanced by the CPU

## BIOS

- A real BIOS image (a user's dump or the built-in open-source one); `swi` runs its code. HLE
  (implementing the calls) is not planned — see `bios.md`

## Frontend / Host

- Window + framebuffer presentation (e.g. `winit` + `pixels` / `wgpu`)
- Audio output (`cpal`)
- Input mapping
- Save file persistence
- Debugging is the **headless runner** (`debugger.md`); the frontend has no console panel (it may
  one day serve RSP for in-place debugging).

## Testing Infrastructure

- Per-instruction CPU tests (ARM7TDMI single-step JSON test suites, test ROMs)
- Test ROM harness (jsmolka's gba-tests, mGBA suite, armwrestler, tonc demos)
- Framebuffer hash / screenshot comparison for PPU regression
- *(Optional)* Trace logger to diff execution against a reference emulator

