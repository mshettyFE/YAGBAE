# Status

What's left across the project, gathered from the code and the per-doc "Order of work" /
"Open" / "Not yet" sections. The core is feature-complete: a GBA's CPU (ARM and THUMB,
exceptions), bus and memory, cartridge (SRAM, Flash, EEPROM, RTC), PPU (every mode, layer,
effect, window and mosaic), APU (PSG, Direct Sound, mixer, host output), DMA, timers,
interrupts, halt/stop, keypad, scheduler and BIOS all work and are tested. What remains is
mostly verification, deliberate stubs, platform/polish work, and the items below. Each names
the doc that owns it.

## Core (`yagbae-core`)

- **Serial / link port** (`serial.rs`): a stub. The registers follow GBATEK, but a transfer
  completes at once and nothing is attached. Link cable is a non-goal (`goals.md`), so this
  only bites games that poll SIO (and `JOYCNT`, also plain storage) and wait for a peer.
- **PPU fine detail** (`ppu.md`): it draws everything GBATEK describes. What's left is the
  *verify* list — the pixel pipeline's offset, tile-fetch timing, the sprite budget's edge
  cases, the sprite line buffer's timing, window and mosaic edge cases, affine and effect
  rounding, forced blank's two lines. Test ROMs settle them.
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

- **LCD colour correction** (step 4): not started.
- **Audio-buffer pacing** (step 5): deferred; the ring absorbs drift, a fill-trim is the fix.
- **In-place debugging** (step 6, optional): serve RSP from a running frontend.
- **Browser (WASM) + mobile** (step 7): **largely done** — see the section below and
  `wasm_mobile_build.md` for the per-piece status. What's left is listed there.
- **Open ROM (web)** (`frontend.md` Open): **done** — the corner **Open ROM** `<label>` opens a
  hidden `<input type="file">` and `main.js` hands the bytes to `WebHandle::open_rom`. That is the
  only web entry point: `Action::OpenRom` is `web_unavailable` (no menu item, no `Ctrl+O`), since
  `rom_dialog` is `None` on the web.
- **Save states**: the slot panel is done, with **thumbnails**, **per-slot timestamps** and
  **quick save/load** (`QuickSave`/`QuickLoad`, the most recently used slot; `savestate.md`,
  `wasm_mobile_build.md`). Still open: an auto-"resume" state.

## Web / mobile (`wasm_mobile_build.md`)

Done: the wasm build (glow renderer, static output, `wasm-opt`), on-the-fly device detection and
the desktop/touch layout split, touch controls (multi-touch + mouse fallback), web keybindings
(the meaningless actions unbound/refused), baked-in BIOS and oversized-ROM refusal, pause when
hidden, the default ROM + Open ROM picker, the touch menu sheet, the save-state panel with
thumbnails (plus quick save/load and per-slot timestamps), browser storage (IndexedDB `WebStore`),
Web Audio (gesture-unlocked), and an **About** panel (`Help ▸ About`) with the built-in BIOS's
licence.

Left: **"fill" (non-integer) scaling**; an **in-app settings view** (edit the config in-app); the
**browser download/pick plumbing** for export/import (the bundle format itself is done — see
below); polish (safe areas, auto-hiding chrome, haptics); and the **persist the ROM** decision
(resume, off by default).

**Export/import** (`store::bundle`): a game's files as one flat, uncompressed **CBOR** item with a
fixed magic/version and a **whitelist** of the game's own keys — an imported file can only write the
emulator's own slots, never an arbitrary key or path, and `import` is all-or-nothing. `Paths::backup_keys`
lists them; `Emulator::export_backup`/`import_backup` drive it. The browser download/pick glue is the
remaining step (native writes/reads beside the save; the web needs a `Blob` download and a file input).

## Save states / rewind

- **Rewind snapshots** (`frontend.md`): the ring clones a full `Gba::machine` (about 0.5 MB)
  every `interval` frames. A delta or compressed snapshot would make it cheaper and deeper.
- **Load leaving save data alone** (`savestate.md`): mGBA has the flag. Also open: state
  compression and format evolution/conversion.
- **Slot-preview screenshots**: **done** — a half-size `Thumbnail` inside the state (mandatory;
  `savestate.md`), shown in the slot panel.

## Bug reports (`report.md`)

The **capture mechanism** is in the tree: a bounded, always-on input log (`Gba::history`), a coarse
anchor ring (`session::Anchors`, `[report]` on by default), and `Action::Report` (`Shift+B`) writing
the `<state>` + `<replay>` pair, a PNG and a minimal manifest through the `Store` (so it persists on
the web via `WebStore`, though there's no way to get the files *out* of the browser yet). It's
`web_unavailable` for that reason. Still to do: the runner's **`report` / `report check`**;
**submission** (the email + zip plan, or a hosted endpoint); `missing_hardware`, notes and the
timeline option in the manifest; **auto-capture on panic** (native hook, web pre-stash); and a
single-file bundle.

## Configuration (`frontend.md` Open)

- **A per-game override keyed by ROM hash**, for hacks and revisions sharing a game code.
- **Physical gamepads (`gilrs`)**: not planned; `[input]` would gain a pad table beside
  `[input.buttons]`.

## Goals / stretch (`goals.md`)

- **JIT recompiler**: a stretch goal, not started.
- **HLE BIOS**: `goals.md` lists it as a secondary goal, but `bios.md` says it isn't planned —
  worth reconciling.
- **Fuzz test** for the ROM/BIOS/save parsing boundary (a boundary the frontend now feeds
  untrusted bytes into).

## Stashed work

- `stash@{0} Load rom on web functionality`, and two old rewind-compression stashes are unapplied
  local work. (The bug-reporting stash was applied and dropped.)
