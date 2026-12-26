# Frontend

The program a person plays with: `yagbae-frontend <rom> [--config <file>]`. A window showing the
game, the keyboard as the pad, saves kept on disk. The core does no IO; everything here is the
frontend's. The debugger (`debugger.md`) is separate, and its interface is the **headless
runner**, not here: a console panel would duplicate that command set with less scriptability,
so the frontend has none. (Debugging a *live* session, if ever wanted, is the frontend
**serving RSP**, so GDB or the client attaches to the running game.)

## Decisions

- **eframe (egui)**: one codebase for native and, later, the browser; egui gives the overlay
  and any future panels. Heavier than a bare window (pixels, softbuffer), accepted for that.
- **Single-threaded**: the emulator runs in the UI's update. A release build runs about 7x full
  speed (`thumb.gba`, 2026-12), so there's room; a separate thread only if that changes.
- **Pacing by timer, by default**: the GBA's own rate, 280896 cycles a frame at 2^24 Hz
  (59.73 frames a second), by the clock, catching up at most 4 frames at once and giving up on
  time lost beyond that (a dragged window, a sleeping machine). The clock counts **real** frames
  (the given-up time included), so fast-forward — which multiplies only the frames run, not the
  clock — stays steady rather than bursting, and the `F10` overlay reads the frames actually run.
  `pacing = "vsync"` runs a
  frame per display refresh instead: smoother, 0.45% fast at 60 Hz, wrong on faster displays.
- **Sound**: the core queues DAC samples (`audio::Queue`); the frontend resamples them to the
  device's rate and plays them through a cpal stream (`audio.rs`), with a volume/mute action and
  the `F10` overlay. Pacing by the audio buffer is deferred (the ring absorbs drift; a
  fill-trim is the smaller fix if it ever clicks).
- **The BIOS**: `system.bios` (an official dump the user owns), else the built-in Cult-of-GBA
  BIOS (MIT: its licence must travel with the program, so `--licenses` prints it). Most games
  call the BIOS, so running without one isn't offered. Start-up says which BIOS is in use.
- **The picture**: BGR555 widened to 8 bits a channel (`c << 3 | c >> 2`: 0 stays 0, 31 becomes
  255), integer scaling in physical pixels, nearest-neighbour, centred on black. **Fullscreen**
  (`F11`, the `fullscreen` action) always fits the screen at the largest integer scale,
  ignoring `video.scale`, so a fixed window scale doesn't leave the picture small on a monitor.
  It is kept as `video.fullscreen`, written back like the volume, so the next start opens
  fullscreen (`main.rs` sets the viewport from it).
- **Where the buttons come from**: each frame the held GBA buttons are the union of every
  input source: the keyboard (the bindings), the touch controls on mobile (step 7), and a
  browser gamepad if ever wanted. `keys_held` combines the sources; the opposite-directions
  rule applies after combining.
- **Keys**: egui's `Key` variant names (`"X"`, `"ArrowUp"`, `"Num0"`), exact and
  case-sensitive. Left+Right and Up+Down together count as neither, unless
  `allow_opposite_directions` (a real pad can't press both, and some games misbehave).
- **Saves**: `<rom name>.sav` beside the ROM (or in `saves.directory`), loaded at start
  (`Cartridge::with_save`). Written once unchanged for `write_after_ms` (default a second, so a
  game writing over several frames is written once), atomically (a temporary file renamed over
  the old), so a crash never leaves half a save. **Not on exit**: a change made in the last
  `write_after_ms` before closing is lost.
- **Development builds**: `cargo run --profile play -p yagbae-frontend -- <rom>`, a dev build with
  the core optimized; unoptimized it can't keep full speed. Dev and test builds keep the core
  at opt-level 0 for debugging.

## The configuration file

Every setting in one TOML file (`config.rs`), **owned by the application**: it reads the file
at start and writes it whole (`Config::file`) when a setting changes — a rebind, or a setting an
action changes at run time (`audio.volume`, `video.fullscreen`, and later `video.scale`), re-checked first
(`Config::checked`) and written through the `Store`. It stays valid TOML a person can edit, but
nothing is designed around hand-editing: paths are used as written (the application writes
absolute ones; no `~`), and there are no comments to keep.

- **The defaults are code**: `Config::default()`, nowhere else. Serialized (serde), they're
  the table a file is merged onto and the file `--write-config` writes. So the generated file
  has no comments (the types' doc comments are the documentation), and settings that are
  `None` by default (`system.bios`, `saves.directory`) aren't in it: TOML has no null.
- **At run time, a nested table**: the defaults, with the file's tables merged in key by key
  (the file wins). `Config` is that table checked and typed (`Config::from_table`); something
  changing a setting at run time edits the table and checks it again.

- **Where**: `--config <file>`, else the platform's per-user config directory
  (`$XDG_CONFIG_HOME`/`~/.config` on Linux, `~/Library/Application Support` on macOS, `%APPDATA%`
  on Windows), then `yagbae/config.toml`. None there: the defaults, and start-up says where it
  looked. A file named with `--config` must exist.
- **Settings only**: what the emulator produces (saves, later the RTC's settings and save
  states) lives beside the ROM, not in the configuration.
- **Sound**, `[audio]`: `volume` (0–100%), the output level. Muting is a run-time action, not a
  setting.
- **Picture and run speed**, `[video]`: `scale` (integer; 0 = the largest that fits, what
  `scale_up` / `scale_down` step from), `fullscreen`, `pacing` (`timer` or `vsync`),
  `fast_forward` and `fast_forward_toggle` (frames per paced frame while fast-forward is held
  or toggled: mGBA's two speeds; **`uncapped`** = as fast as the host can run) and `slow_motion`
  (one frame every this many paced frames; 2 is half speed). Scaling and fullscreen are written
  back when the action changes them.
- **Rewind**, `[rewind]`: `enabled` (**off by default** — a snapshot is a full machine, cloned
  every `interval` frames, so the memory and the clone are paid whether or not rewind is used),
  `interval` (frames between `Gba::machine` snapshots) and `size` (how many the ring keeps).
  With it on, the two trade rewind length for memory: the defaults keep about two seconds at
  30 MB. The `rewind_toggle` action flips `enabled` at run time, and the first rewind request
  (`\`` or the menu) turns it on too — **lazy enable**, so the hold just works without finding the
  toggle. Either way the ring starts fresh, and the change isn't written back, so the file keeps
  the boot default.
- **Input**, `[input]`: `allow_opposite_directions`; `[input.buttons]`, the host key for each
  GBA button (egui's `Key` variant names); `[input.hotkeys]`, the emulator's own commands, one
  **chord** (`"Ctrl+R"`, a `Chord`) per action, each optional. The binding types are in
  `keys.rs`, kept apart because they differ: button keys feed the console (the `Keys` sent each
  frame), a fixed set of ten, all always bound, with the opposite-directions rule; hotkeys
  drive the frontend and never reach the core. Rebinding is on `Input`, which sees both groups:
  `rebind_button` / `rebind_action` refuse a taken binding (`Err(KeyTaken)`, naming it; nothing
  changed), and `Input::check`, run on every load, rejects a file where a key is two buttons',
  two actions share a chord, or a bare chord uses a button's key. `ButtonKeys::set` and
  `Hotkeys::set` are the unchecked parts underneath.
- **The remap window** (Input ▸ Remap keys…): a window listing every button and action with its
  binding, each clickable to arm the next key press (a bare key for a button, a chord for an
  action; Escape cancels). While armed the game sees no keys. A rebind goes through the same
  `Input::rebind_*` checks as a file, so a conflict is refused and shown in the window rather
  than kept; a success writes the configuration back. The opposite-directions rule is a
  checkbox in the same window, and the game is **paused while the window is open** (the
  player's own pause state is put back when it closes).
- **Strict**: an unknown key, or a value that isn't one, is an error naming its key path
  (`in video.pacing`); a syntax error gives the line. Every key optional (the defaults fill
  in).
- **Only what's acted on**: a key appears with the feature that uses it, so the file never
  accepts a setting that does nothing.
- **Per game, in their own file**, `games.toml` beside `config.toml` (`games.rs`), as mGBA keeps
  its overrides apart from its settings: a table per game, keyed by the header's
  four-character game code (offset `0xAC`), which survives renaming and is shared by a hack and
  its original: `[BPEE] backup_type = "flash128k"` and `rtc = true` so far (`backup_type`, not
  "save type": the chip is the backup, `cartridge.md`). **Overrides only**, for what detection
  gets wrong: detected values are never stored, so it grows only with games that need one.
  Missing: none.
  Codes must be four letters or digits. Save files are keyed differently, by ROM file name, so
  a hack and its original never share a save.
- **Not reloaded** while running.

## Layout

- the crate is a **library** (`lib.rs`: `app`, `audio`, `config`, `games`, `keys`, `rtc`,
  `session`, `store`) with two entry points: `native.rs` (the command line, `std::fs` for the
  ROM and BIOS, `cpal`, `eframe::run_native`; the `yagbae-frontend` binary is a thin wrapper over
  it) and, on wasm, `web.rs` (`eframe::WebRunner` over a canvas, started from JavaScript, with a
  browser `Store`). The same app runs under both.
- `config.rs`: the file's structure, parsing and checking, writing it, the default file.
- `keys.rs`: the key binding types (`ButtonKeys`, `Hotkeys`).
- `games.rs`: the per-game overrides and their file.
- `session.rs`: the logic as plain, tested functions: colours, keys, pacing, when to write a
  save, game codes, every per-game file path (`Paths`), scaling steps (`scale_up` /
  `scale_down`), the rewind ring (`Rewind`), and `Build` (the ROM/BIOS and fixed
  choices a console is built from, used again by reset).
- `store.rs`: where stored data is read and written (the configuration, `games.toml`, save
  files): the `Store` trait (`load` a key's bytes, or `None`; `save` them whole or not at
  all), and `Files`, the native store (the atomic write; missing directories created). The ROM
  and the BIOS aren't stored data, so `main.rs` reads them directly.
- `app.rs`: the thin eframe layer: per update, keys in, frames run, the picture updated, the
  save written when due; drawing. `logic` runs one update as **named phases whose order is
  explicit** (`read_intent` → `apply_actions` → `set_keys` / `sync_remap_pause` →
  `run_frames` / `step_back` → `present` → `tick`), passing the input between them as values
  (`Intent`, `Requests`) rather than state on the emulator, so a phase's data dependencies are
  the compiler's to enforce. `Emulator::new(Setup)` derives the live bindings, pacing,
  volume and timeline rings from the configuration, so a caller (or the tests) can't drift from
  it. `reset` rebuilds the console from `Build`, seeding the backup chip with its current
  contents and the clock with its current time, and re-attaching tracing and sound; `open_rom`
  rebuilds the whole session (`Build`, `Paths`, save, clock) around another ROM from its bytes and
  a name, reached from a dropped file or the platform's Open ROM picker (`rom_dialog`; `rfd`
  natively).
  The menu bar
  is a free function (`menubar`) taking the emulator's `checked` query (one place that reads
  every toggle's state, wherever it lives), so a click is just an `Action`; the action handling
  (`apply`) is shared with the hotkeys, unit tested, and leaves a `Notice` (the transient
  confirmation). `checked` and `apply` are the only per-action edits a new toggle needs (plus a
  field for state the frontend didn't already keep). `remap_window` lists the bindings and arms
  capture, and `capture_key` reads the frame's key event to rebind (or to cancel on Escape).

## Order of work

1. **Play** (done): window, scaling, keyboard, timer pacing, BIOS, saves, the configuration
   file.
2. **The RTC**: `rtc = true` per game (`games.toml`); the frontend passes a start time and
   `RtcSettings` to `Cartridge::with_rtc`, and keeps both in `<rom name>.clock` beside the save.
   The start defaults to the system clock (local time, a time crate in the frontend), but the
   user can set it to anything. **Frozen between sessions**: the clock advances in emulated
   cycles only while playing, never re-synced to host time — the point of the emulator is more
   control than the device, so jumping the date forward is a feature. The battery is **never
   reported dead** (the control's power-lost bit stays clear), so games don't show the
   dry-battery message (`cartridge.md`).
3. **Actions and hotkeys.** The emulator's own commands are **actions** (an `Action` enum),
   not keys: each can be triggered by a key or chord, an on-screen button, or a menu item, so
   the same commands work on a phone with no keyboard (step 7). `[input.hotkeys]` holds the
   chord per action; touch layouts and menus name the same actions. **Built so far**: the
   `Action` enum (fixed commands, plus `SaveState(n)` / `LoadState(n)` for the nine slots),
   `Chord`, `[input.hotkeys]`, `Input::check` / `rebind_action`, and: fast-forward (hold and
   toggle), slow motion, pause, frame advance, reset, rewind, fullscreen and scaling,
   screenshot, replay, the timeline toggle and dump, the overlay, mute/volume, save/load state
   slots and quit. A **top menu bar** (File / Emulator /
   Input / Audio / Debug) runs the same actions, so the commands are reachable without a
   keyboard; a clicked item is queued and applied in `logic` next frame, so a menu frame-advance
   runs a frame. (A **hold** action — fast-forward, rewind — has no menu item: a click can't be
   held.) Toggle items carry a `✓` and show the action's chord. The **Input** menu opens
   the remap window (above). Every action that does something leaves a brief **notice** (a
   transient confirmation at the bottom-left, ~2 s, newest replaces oldest): the state a toggle
   ended in, a file written, or a refusal in red. It shows whether or not the `F10` overlay is
   on, so a hotkey-only action (save/load state, screenshot) still has a cue. Every row below is
   built. The suggested defaults (letters preferred where the browser owns the usual key):

   | Action | Default key | Kind | Needs |
   |---|---|---|---|
   | Fast-forward | Tab | hold | **done**: `video.fast_forward` (a multiple, or `uncapped`) |
   | Fast-forward toggle | Shift+Tab | toggle | **done**: its own `video.fast_forward_toggle` (mGBA keeps two), `uncapped` allowed |
   | Pause / resume | P | toggle | **done**: stop running frames |
   | Frame advance | N | press, repeats held | **done**: one frame while paused |
   | Reset | Ctrl+R | press | **done**: `Build` holds the ROM and BIOS, and `reset` rebuilds the console with the chip's current save and the clock's current time |
   | Slow motion | Shift+S | toggle | **done**: `video.slow_motion` (a divisor below 1x), with the remainder carried between updates |
   | Save state n / load state n | Shift+F1-F9 / F1-F9 | press | **done**: `save_state` / `load_state` to `<rom>.ss<n>` via the `Store` (`savestate.md`) |
   | Quick save / load (last-used slot) | Ctrl+S / Ctrl+L | press | **done**: `QuickSave`/`QuickLoad`, the most recently used slot; on the web Ctrl+L may be the browser's address bar |
   | Rewind | ` | hold | **done** (opt-in): a ring of `machine()` snapshots (ROM-free) every `rewind.interval` frames, `rewind.size` of them, once `rewind.enabled` or the first request |
   | Rewind on/off | Shift+W | toggle | **done**: flips `rewind.enabled` at run time, starting a fresh ring |
   | Screenshot | F12 | press | **done**: a PNG encoder (shared with the debugger's `dump screen`) |
   | Fullscreen | F11 | toggle | **done**: `video.fullscreen`, written back, and eframe's viewport command |
   | Scale up / down | Ctrl+= / Ctrl+- | press | **done**: `video.scale`, written back, stepping from the window's fit |
   | FPS / speed overlay | F10 | toggle | **done**: an egui overlay (rate, volume, underruns, dropped samples, rewind depth) |
   | Layer toggles (BG0-3, OBJ) | Ctrl+1-5 | toggle | **done**: `Gba::set_layer_hidden` (a PPU view switch), under Debug ▸ Layers |
   | Open ROM | Ctrl+O | press | **done**: `rfd` natively (`rom_dialog`), and a dropped file opens a ROM everywhere; on the web the corner **Open ROM** `<label>`/`<input>` is the entry point, and the action is `web_unavailable` (no menu item or hotkey) |
   | Quit | Ctrl+Q | press | **done**: closes the window (`ViewportCommand::Close`) |
   | Replay record on/off | Shift+R | toggle | **done**: capture the state + log; write `<rom>.replay` + `<rom>.state` (`debugger.md`); F7 is a state slot |
   | Timeline toggle | Shift+T | toggle | **done**: tracing on/off (`debugger.md`) |
   | Dump | Shift+D | press | **done**: write `<rom>.timeline` and, if recording, the replay pair |
   | Mute / volume | M, Ctrl+Up/Down | press | **done**: sound (`audio.volume`), a run-time mute |

   - **Chords**: a binding is a key plus modifiers (`"Ctrl+R"` in the file), a `Chord`, not a
     bare `egui::Key`; conflicts compare whole chords, so Tab and Shift+Tab don't clash. Matching
     is exact (`Modifiers::matches_exact`), unlike egui's `consume_shortcut`, which ignores an
     extra Shift or Alt — so a plain `Tab` never fires on `Shift+Tab`.
   - **Hold or press** per action; **optional**: an action may be unbound (unlike buttons), so
     the defaults can be generous.
   - **Conflicts with the buttons**: an action chord may use a button's key only with modifiers
     (a bare one would shadow the button, and is refused by `Input::check` and `rebind_action`).
     While such a chord is held, that button's input is suppressed, so `Shift+S` (slow motion)
     doesn't also press the `S` button. No two actions share a chord. Rebinding refuses a taken
     binding, naming it (`KeyTaken`).
   - **Order**: **done**: fast-forward (both), pause, frame advance, reset, slow motion,
     fullscreen, scale, rewind, screenshot, replay, the timeline toggle and dump, the overlay,
     mute/volume, save/load state slots, quit, the menu bar, the key remapper and the layer
     toggles, and the ROM switching behind a dropped file, and the **Open ROM** picker (`rfd`,
     completing step 3).
4. **LCD colour correction.**
5. **Sound** — **done** except pacing: the core queues DAC samples (`audio::Queue`), the
   frontend resamples and plays them (`cpal`, `yagbae-frontend/src/audio.rs`), with mute/volume
   and the `F10` health overlay. **Pacing by the audio buffer** is deferred: the ring absorbs
   drift, and a fill-trim (nudging the resampler ratio from the buffer level) is the smaller fix
   if glitches show.
6. **In-place debugging (optional).** The debugger's interface is the headless runner
   (`debugger.md`), not a frontend panel: the same command set in a window is less scriptable
   for no new reach. If debugging a live, pictured session is ever wanted, the frontend
   **serves RSP** (the runner's stub) so GDB or `tools/yagbae_rsp.py` attaches to the running game;
   input logs + save states already cover "reproduce it headlessly".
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
     `--write-config`, `--licenses` and exit codes become a settings view, an about panel (**done**:
     `Help ▸ About`, showing the version and the built-in BIOS's licence), and errors in the UI or
     the console.
   - **Time** (done): `std::time::Instant::now()` panics on `wasm32-unknown-unknown`, so
     `main.rs` and `app.rs` use `web-time`'s `Instant` (the same as `std`'s natively). The
     pacing maths is unchanged.
   - **Keys the browser keeps**: Tab moves focus, and F5, F11 and Ctrl+W/T/N can't be caught.
     The button defaults are safe; some action defaults (Tab, the F keys) need web defaults
     of their own.
   - **Speed**: WebAssembly runs somewhat slower than native, and a phone is slower than a
     desktop; with about 7x headroom natively there's probably room, but measure on a mid-range
     phone. If short: frame skipping (draw fewer frames, emulate all of them).
   - **Audio**: only after a user gesture (a click or tap).
   - **No debugger**: no RSP server, commands or scripting in the web build. The browser build is
     for playing; debugging is done natively. Input is still recorded, so a bug seen on
     the web replays natively (`debugger.md`).
   - **Mobile** (playable on a phone, no keyboard):
     - **Touch controls**: a D-pad, A, B, L, R, Start and Select drawn on screen, multi-touch
       (right held while A is pressed), from egui's per-finger `Event::Touch`; and on-screen
       buttons or a menu for the actions (step 3).
     - **Layouts**: portrait (the screen above, controls below) and landscape (the screen in
       the middle, controls at the sides or over it).
     - **Scaling**: a "fill" option (non-integer, keeping 3:2) beside integer scaling, which
       wastes much of a small screen.
     - **Settings**: an in-app settings view, editing the run-time table and saving it (the
       application owns the configuration anyway).
     - **The page**: pause when it's hidden; optionally installable to the home screen (a web
       app manifest) for fullscreen play.
   - **Prepared natively** (done): stored data goes through `store.rs`'s `Store` (load / save
     a key's bytes); the web needs a second implementation over browser storage, the same
     keys as names. The crate is a library plus two entries — native `native.rs` (the command
     line, `std::fs`, `cpal`) behind the `yagbae-frontend` binary, and a wasm `web.rs`
     (`eframe::WebRunner` over a canvas, started from JavaScript) — and `yagbae-frontend` builds
     for `wasm32-unknown-unknown` in that shape. What's left for the browser is the storage
     impl, the pickers, touch/layout, and verifying `cpal`'s Web Audio path.

## Open

- ~~A **browser file input** for Open ROM on the web~~ — **done**: a corner `<label for="rom">`
  **Open ROM** button opens a hidden `<input type="file">`, and `main.js` hands the bytes to
  `WebHandle::open_rom` (`wasm_mobile_build.md`). It is the only web entry point: `Action::OpenRom`
  is `web_unavailable` (the File menu drops it and `Ctrl+O` is unbound, since `rom_dialog` is
  `None` on the web).
- Whether `missing_hardware()` should be reported at exit, as a hint about what a game used
  that isn't emulated.
- A per-game key by ROM hash, for hacks and revisions sharing a game code.
- Physical gamepads (`gilrs`): not planned for now. If they come, `[input]` gets a table for
  the pad's buttons beside `[input.buttons]` (the keyboard's).
