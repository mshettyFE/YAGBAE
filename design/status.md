# Status

What's left across the project, gathered from the code and the per-doc "Order of work" /
"Open" / "Not yet" sections. The core is feature-complete: a GBA's CPU (ARM and THUMB,
exceptions), bus and memory, cartridge (SRAM, Flash, EEPROM, RTC), PPU (every mode, layer,
effect, window and mosaic), APU (PSG, Direct Sound, mixer, host output), DMA, timers,
interrupts, halt/stop, keypad, scheduler and BIOS all work and are tested. What remains is
mostly verification, deliberate stubs, and platform work. Each item names the doc that owns it.

## Core (`gba-core`)

- **Serial / link port** (`serial.rs`): a stub. The registers follow GBATEK, but a transfer
  completes at once and nothing is attached. Link cable is a non-goal (`goals.md`), so this
  only bites games that poll SIO (and `JOYCNT`, also plain storage) and wait for a peer.
- **Open bus** (`bus.md`): the latch and DMA moves are done; the IO decoder rule is left.
  Unused and write-only IO in `0x000`–`0x3FF` should read as open bus when the whole word is
  unused or write-only (they're plain fallback storage echoing writes for now).
- **PPU fine detail** (`ppu.md`): it draws everything GBATEK describes. What's left is the
  *verify* list — the pixel pipeline's offset, tile-fetch timing, the sprite budget's edge
  cases, the sprite line buffer's timing, window and mosaic edge cases, affine and effect
  rounding, forced blank's two lines — plus reading the write-only registers as open bus. Test
  ROMs settle them.
- **APU**: complete (PSG, Direct Sound, mixer, host output); two stale "stub" comments to
  delete (`apu.rs`).
- **BIOS** (`bios.md`): a real dump or the built-in Cult-of-GBA image. **HLE is not planned.**
  The BIOS read latch is only checked against `skip_bios`; `JOYCNT`/serial stay plain storage.

## Debugger / headless

- **mGBA suite baseline** (`debugger.md`, step 2): check in its scores and failing entries, and
  a test that runs it through the runner and compares. The biggest single test gap.
- **`missing_hardware()`** (`frontend.md`, `debugger.md`): implemented as a profile, but nothing
  reports it; whether start-up or exit should, and what it says, is open.
- **RSP/GDB interop** (`rsp_testing.md`): re-check against GDB/LLDB with the wire-tap proxy.
- **`until`'s 600-frame default** (`headless.md`): worth revisiting.
- **BizHawk input-log translation** (`debugger.md`): per-frame vs cycle-stamped, so a mapping
  rather than a shared layout.

## Frontend (`frontend.md`)

- **Open ROM picker** (`frontend.md` Open): `open_rom` takes the ROM's bytes and a name and
  works from a dropped file; the action needs a dialog (`rfd`) or a web file input to supply them.
- **LCD colour correction** (step 4): not started.
- **Audio-buffer pacing** (step 5): deferred; the ring absorbs drift, a fill-trim is the fix.
- **In-place debugging** (step 6, optional): serve RSP from a running frontend.
- **Browser (WASM) + mobile** (step 7): the crate is already a library with a wasm `web.rs`
  (`WebRunner`) entry and builds for `wasm32-unknown-unknown`; what's left is the browser
  `Store` (browser storage), the pickers and mobile UI, storage-backed configuration and saves,
  touch controls, portrait/landscape layouts, non-integer "fill" scaling, an in-app settings
  view, the page-lifecycle pause, and verifying `cpal`'s Web Audio path (after a user gesture).

## Save states / rewind

- **Rewind snapshots** (`frontend.md`): the ring clones a full `Gba::machine` (about 0.5 MB)
  every `interval` frames. A delta or compressed snapshot would make it cheaper and deeper.
- **Load leaving save data alone** (`savestate.md`): mGBA has the flag. Also open: state
  compression, slot-preview screenshots, and format evolution.

## Configuration (`frontend.md` Open)

- **A per-game override keyed by ROM hash**, for hacks and revisions sharing a game code.
- **Physical gamepads (`gilrs`)**: not planned; `[input]` would gain a pad table beside
  `[input.buttons]`.


