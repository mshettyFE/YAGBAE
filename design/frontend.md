# Frontend

The program a person plays with: `gba-frontend <rom> [--config <file>]`. A window showing the
game, the keyboard as the pad, saves kept on disk. The core does no IO; everything here is the
frontend's. The debugger (`debugger.md`) is separate, and meets the frontend later in a console
panel.

## Decisions

- **eframe (egui)**: one codebase for native and, later, the browser; egui gives the debugger's
  panels when they come. Heavier than a bare window (pixels, softbuffer), accepted for that.
- **Single-threaded**: the console runs in the UI's update. A release build runs about 7x full
  speed (`thumb.gba`, 2026-12), so there's room; a separate thread only if that changes.
- **Pacing by timer, by default**: the GBA's own rate, 280896 cycles a frame at 2^24 Hz
  (59.73 frames a second), by the clock, catching up at most 4 frames at once and giving up on
  time lost beyond that (a dragged window, a sleeping machine). `pacing = "vsync"` runs a
  frame per display refresh instead: smoother, 0.45% fast at 60 Hz, wrong on faster displays.
  Later, with sound, the audio buffer should drive pacing.
- **The BIOS**: `system.bios` (an official dump the user owns), else the built-in Cult-of-GBA
  BIOS (MIT: its licence must travel with the program, so `--licenses` prints it). Most games
  call the BIOS, so running without one isn't offered. Start-up says which BIOS is in use.
- **The picture**: BGR555 widened to 8 bits a channel (`c << 3 | c >> 2`: 0 stays 0, 31 becomes
  255), integer scaling in physical pixels, nearest-neighbour, centred on black.
- **Keys**: egui's `Key` variant names (`"X"`, `"ArrowUp"`, `"Num0"`), exact and
  case-sensitive. Left+Right and Up+Down together count as neither, unless
  `allow_opposite_directions` (a real pad can't press both, and some games misbehave).
- **Saves**: `<rom name>.sav` beside the ROM (or in `saves.directory`), loaded at start
  (`Cartridge::with_save`). Written once unchanged for `write_after_ms` (default a second, so a
  game writing over several frames is written once), atomically (a temporary file renamed over
  the old), so a crash never leaves half a save. **Not on exit**: a change made in the last
  `write_after_ms` before closing is lost.
- **Development builds**: `cargo run --profile play -p gba-frontend -- <rom>`, a dev build with
  the core optimized; unoptimized it can't keep full speed. Dev and test builds keep the core
  at opt-level 0 for debugging.

## The configuration file

Every setting in one TOML file (`config.rs`), **owned by the application**: it reads the file
at start and writes it whole (`Config::file`) when a setting changes (a rebind, say). It stays
valid TOML a person can edit, but nothing is designed around hand-editing: paths are used as
written (the application writes absolute ones; no `~`), and there are no comments to keep.

- **The defaults are code**: `Config::default()`, nowhere else. Serialized (serde), they're
  the table a file is merged onto and the file `--write-config` writes. So the generated file
  has no comments (the types' doc comments are the documentation), and settings that are
  `None` by default (`system.bios`, `saves.directory`) aren't in it: TOML has no null.
- **At run time, a nested table**: the defaults, with the file's tables merged in key by key
  (the file wins). `Config` is that table checked and typed (`Config::from_table`); something
  changing a setting at run time edits the table and checks it again.

- **Where**: `--config <file>`, else `$XDG_CONFIG_HOME/gba-redux/config.toml`, else
  `~/.config/gba-redux/config.toml`. None there: the defaults, and start-up says where it
  looked. A file named with `--config` must exist.
- **Settings only**: what the emulator produces (saves, later the RTC's settings and save
  states) lives beside the ROM, not in the configuration.
- **Input**, `[input]`: `allow_opposite_directions`; `[input.buttons]`, the host key for each
  GBA button (egui's `Key` variant names); `[input.hotkeys]`, the emulator's own keys
  (fast-forward, pause, ...), empty until each hotkey's feature is built. The binding types are
  in `keys.rs`, kept apart because they differ: button keys feed the console (the `Keys` sent
  each frame), a fixed set of ten, all always bound, with the opposite-directions rule;
  hotkeys drive the frontend and never reach the core, an open-ended set, each optional.
  Rebinding is on `Input`, which sees both groups: `Input::rebind_button` refuses a key with
  another use, a button's or a hotkey's (`Err(KeyTaken)`, naming it; nothing changed), and
  `Input::check`, run on every load, rejects a file where a key is two buttons', or both a
  button's and a hotkey's. `ButtonKeys::set` is the unchecked part underneath.
- **Strict**: an unknown key, or a value that isn't one, is an error naming its key path
  (`in video.pacing`); a syntax error gives the line. Every key optional (the defaults fill
  in).
- **Only what's acted on**: a key appears with the feature that uses it, so the file never
  accepts a setting that does nothing.
- **Per game, in their own file**, `games.toml` beside `config.toml` (`games.rs`), as mGBA keeps
  its overrides apart from its settings: a table per game, keyed by the header's
  four-character game code (offset `0xAC`), which survives renaming and is shared by a hack and
  its original: `[BPEE] backup_type = "flash128k"` so far (`backup_type`, not "save type": the
  chip is the backup, `cartridge.md`). **Overrides only**, for what detection gets wrong:
  detected values are never stored, so it grows only with games that need one. Missing: none.
  Codes must be four letters or digits. Save files are keyed differently, by ROM file name, so
  a hack and its original never share a save.
- **Not reloaded** while running.

## Layout

- `main.rs`: the command line, loading the ROM, BIOS, configuration and save, building the
  `Gba`, opening the window.
- `config.rs`: the file's structure, parsing and checking, writing it, the default file.
- `keys.rs`: the key binding types (`ButtonKeys`, `Hotkeys`).
- `games.rs`: the per-game overrides and their file.
- `session.rs`: the logic as plain, tested functions: colours, keys, pacing, when to write a
  save, game codes, file paths.
- `store.rs`: where stored data is read and written (the configuration, `games.toml`, save
  files): the `Store` trait (`load` a key's bytes, or `None`; `save` them whole or not at
  all), and `Files`, the native store (the atomic write; missing directories created). The ROM
  and the BIOS aren't stored data, so `main.rs` reads them directly.
- `app.rs`: the thin eframe layer (untested): per update, keys in, frames run, the picture
  updated, the save written when due; drawing.

## Order of work

1. **Play** (done): window, scaling, keyboard, timer pacing, BIOS, saves, the configuration
   file.
2. **The RTC**: `rtc = true` per game; the start time from the system clock (local time, a
   time crate in the frontend); `RtcSettings` kept in `<rom name>.rtc` beside the save.
3. **Hotkeys**: pause, frame advance, fast-forward, screenshot (PNG, shared with the debugger's
   `dump screen`); an FPS display. With the first hotkey, **key conflicts across the two
   groups**: a key must not be both a button's and a hotkey's (Tab fast-forwarding would also
   press A). Loading already checks it (`Input::check`, through `Hotkeys::bindings`, which each
   hotkey joins), and rebinding a button already refuses a hotkey's key (`Input::use_of`). To
   add then: checking hotkeys against each other, and `Input::rebind_hotkey`, refusing a taken
   key the same way.
4. **LCD colour correction.**
5. **Sound**, with the APU (`cpal`), and pacing by the audio buffer.
6. **The debugger's console panel** (`debugger.md`).
7. **The browser** (WASM, `wasm32-unknown-unknown`, the same eframe `App` in a canvas).
   - **Unchanged**: the core (no IO; serde is fine); `config.rs`, `keys.rs` and `games.rs`,
     which only turn TOML text into types and back (`parse`, `file`): where the text is kept
     is the caller's business; the egui key names; the built-in BIOS (`include_bytes!`); the
     single-threaded loop.
   - **Browser counterparts**: the ROM from a file picker or a dropped file (bytes for
     `Cartridge::new`), not the command line; `config.toml` and `games.toml` as the same TOML
     text in browser storage under a key each, no paths; save files in browser storage
     (IndexedDB for bytes), keyed by ROM name or hash, no atomic write needed, plus export /
     import buttons since a browser can clear its storage; a picked BIOS kept the same way;
     `--write-config`, `--licenses` and exit codes become a settings view, an about panel, and
     errors in the UI or the console.
   - **Time** (done): `std::time::Instant::now()` panics on `wasm32-unknown-unknown`, so
     `main.rs` and `app.rs` use `web-time`'s `Instant` (the same as `std`'s natively). The
     pacing maths is unchanged.
   - **Keys the browser keeps**: Tab moves focus, and shortcuts like Ctrl+W can't be caught.
     The button defaults are safe; hotkey defaults (Tab is the usual fast-forward) may need to
     differ on the web.
   - **Speed**: WebAssembly runs somewhat slower than native; with about 7x headroom natively,
     measure once it runs.
   - **Audio**: only after a user gesture (a click).
   - **Prepared natively** (done): stored data goes through `store.rs`'s `Store` (load / save
     a key's bytes); the web needs a second implementation over browser storage, the same
     keys as names. Native-only parts (the command line, XDG paths, reading the ROM and BIOS
     files) stay in `main.rs`, so a web entry point (`eframe::WebRunner`) can stand in for it
     under `#[cfg(target_arch = "wasm32")]`.

## Open

- Whether `missing_hardware()` should be reported at exit, as a hint about what a game used
  that isn't emulated.
- Config locations on macOS and Windows (only Linux's for now).
- A per-game key by ROM hash, for hacks and revisions sharing a game code.
- Physical gamepads (`gilrs`): not planned for now. If they come, `[input]` gets a table for
  the pad's buttons beside `[input.buttons]` (the keyboard's).
