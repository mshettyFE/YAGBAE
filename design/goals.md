# Project Goals

## Primary Goals

1. **Accurate, playable GBA emulator written in Rust from scratch.**
   Runs commercial games and homebrew at full speed with correct graphics, sound, and saves.
2. **Develop good intuition on proper development**
   Because people have done this before, the point is to build good dev practices which I can transfer 
   - Components (CPU, bus, PPU, APU, DMA, timers, scheduler) communicate through small,
   well-defined interfaces so each can be developed and tested in isolation.
   - This project is ammenable to being TDD (going to try and do this)

## Secondary Goals

- **Debugging tooling**: disassembler, memory viewer, breakpoints, execution trace logging
  (traces diffable against a reference emulator).
- **Cycle-reasonable timing**: wait states, prefetch, and event scheduling good enough for
  timing-sensitive games, without per-cycle lockstep of every component.
- **HLE BIOS option** alongside running a real BIOS dump.
- **Clean, idiomatic Rust**: minimal `unsafe` outside of clearly bounded areas (frontend, JIT).

## Stretch Goal: JIT Recompiler

Translate blocks of guest ARM/THUMB code into native host code, cache them, and run the
cached version on re-entry, skipping the interpreter's per-instruction fetch → decode → dispatch.

## Non-Goals (for now)

- Link cable / multiplayer
- GB/GBC backward-compatibility mode
- Netplay, rewind, shaders, or other frontend extras
- Cycle-perfect accuracy at the cost of the code's clarity
