# WASM / Mobile

The browser build (`wasm32-unknown-unknown`, `eframe`'s `WebRunner`) and its phone layout. The
shared app is `design/frontend.md`'s; this is what changes when it runs in a browser and on a
touch device. `frontend.md` step 7 is the plan this fills in.

## Notes (originally)

- Need to be able to identify which device I am on to choose layout
    - store this permanently b/c dont expect device to change out from under me
- Limited debug capability, so bug reporting needs to be robust
    - Some game data collection which is non-invasive enough to run on mobile, but good enough to be useful
- Mobile should have big (transparent?) buttons, and debug functionality should be swipe down (b/c normal usage does not utilize that motion)
- Web should have most of the same keybindings as native
- Plan on just dumping the wasm onto the client side so I dont need to deal with that noise
- Audio should be mostly the same on both web frontends?

## Status

| Piece | State |
|---|---|
| Browser build, `glow` renderer, static wasm, `wasm-opt` | **done** |
| Device detection (on the fly) + desktop/touch layout split | **done** |
| Touch controls (pure layout + multi-touch machine + mouse fallback) | **done** |
| Web keybindings (unbind the meaningless, refuse rebinds) | **done** |
| BIOS baked in; oversized ROM refused | **done** |
| Pause when hidden | **done** |
| Default ROM + Open ROM picker | **done** |
| Touch menu sheet (☰) | **done** (first cut) |
| Save-state panel (9 slots, thumbnails, timestamps, quick save/load; native and web) | **done** |
| Bug report capture (trailing window, `report.md`) | **done** (native; web submission pending) |
| Browser storage (`WebStore`: config, saves, states) | **done** (IndexedDB) |
| Audio (Web Audio via `cpal`, gesture unlock) | **done** (first cut) |

## Device, layout, and the split

**Detected on the fly, never stored.** The original note said to store the device class, but
detection is cheap and trustworthy, and it's the *viewport* that changes (rotate, resize), not the
device. So there are two axes:

- **`Device`** (`Desktop` | `Touch`): the input modality, detected once at startup. Web:
  `matchMedia("(pointer: coarse)")` or `navigator.maxTouchPoints > 0` → `Touch`; a trackpad is a
  *fine* pointer, so a touchscreen laptop stays `Desktop`. Native: `Desktop` (no touch detection).
- **Viewport**: recomputed every frame, so rotation and resize Just Work.

A `?touch` / `?layout=touch|desktop` URL override forces the layout for desktop testing (parsed by
the pure `session::device_override`).

`session::controls(device, available) -> TouchControls` is pure: it fits the largest 3:2 picture
and looks at the leftover — **bottom band** (tall), **side gutters** (wide), or **overlay** when
there's no room to reserve. `app.rs` branches `ui_desktop` (menu bar + picture) / `ui_touch`
(the reserves/overlay). On touch, integer scaling can later become a **fill** option.

## Touch controls

`touch.rs` is pure (no window, no egui events), so it's unit-tested:

- `Pad::band(rect)` / `Pad::gutter(rect, side)` — geometry (D-pad plus with a dead zone, A/B, L/R,
  Start/Select), `Pad::hit`.
- `Fingers::update(&touches, &pad, allow_opposite) -> Keys` — multi-touch: a finger presses what
  it's over *now* (D-pad slide moves the press; dragging off releases), `End`/`Cancel` release, the
  opposite-directions rule applied last.

`app.rs` adapts `egui::Event::Touch` (phase is `egui::TouchPhase`, not a parallel enum) and falls
back to the **desktop mouse as one finger** until a real touch arrives, so the layout is testable
with a mouse. Touch keys union with the keyboard's, then the rule is re-applied across both.

*Currently a bright-pink debug tint while placement is tuned; revert to translucent before
shipping.*

## Web keybindings

Web keeps native's bindings, **minus the actions that have no place there**. `Action::web_unavailable`
names them and `Config::web_default` unbinds them; the rebind path refuses them. The set:

- `Quit`, `Fullscreen` — window commands eframe's web backend ignores (`window.close()` can't close
  a tab; fullscreen would need the Fullscreen API);
- `ScaleUp`/`ScaleDown` — the browser owns zoom; the canvas fills the viewport;
- `Screenshot`, `Dump`, `ReplayRecord`, save/load state — they write host files, and the web has no
  file model yet (save states return once store + export exist);
- `TimelineToggle`, `ToggleLayer`, `Overlay`, `FrameAdvance` — debug tooling, and the web build is
  for playing.

Everything else (fast-forward, pause, reset, slow motion, rewind, mute, volume) keeps its native
binding. The actions still appear in the menu, unbound; hiding them is separate. **`OpenRom` is
the exception**: it is `web_unavailable` (the browser's own picker stands in), so its File-menu
item is left out and `Ctrl+O` is unbound.

## ROM upload: threat model

It is **not** "run an untrusted binary in a VM": there is no JIT, `yagbae-core` has **no `unsafe`**,
and it runs in a wasm sandbox with no ambient authority (the core is IO-free). A ROM cannot execute
host code or corrupt host memory. The real risks are app availability and the handling *around* the
emulator:

- **Panics on untrusted bytes.** The only directly-reachable ones were the two size asserts
  (`Cartridge::new` 32 MB, `Hardware::load_bios` 16 KB); everything else in the load path is
  bounds-checked.
- **OOM before validation** — reading a multi-GB file into wasm memory. Check `File.size` before
  reading.
- **File name → storage path** — `Paths` derives `<stem>.sav`; a crafted name needs basename
  sanitizing (native especially).
- **Persistence/privacy** — storing the ROM is a persistent copy and an XSS target; don't by
  default.

**Decisions:**

- The **web build always uses the built-in Cult-of-GBA BIOS**; no picker, no `system.bios` path
  (`Config::web_default` clears it, `open_rom` ignores it on the web).
- An **oversized ROM is refused** at the frontend with its size (`open_rom`), *not* run truncated.
  The core still truncates instead of panicking, as a safety net for any caller that bypasses the
  boundary.
- The ROM never leaves the device; "upload" is a local read.
- The picker checks `File.size` before reading and sanitizes the name.
- A **property/fuzz test** (arbitrary bytes through detection + construction never panic) is the
  guarantee to add.

## Pause when hidden (default on)

**A real bug today**: when the tab/app is hidden, eframe still runs `logic` (~1/s via `setTimeout`)
and skips only `ui`; pacing then runs up to `MAX_CATCH_UP` (4) frames per update, so the game
advances ~4 frames/sec in the background (and audio / the emulated RTC drift).

- Detect with `ctx.input(|i| i.viewport().visible()) == Some(false)` — eframe sets
  `ViewportInfo.occluded` on a hidden web tab and on an occluded/minimized native window, so it's
  one cross-platform check, no `web-sys`.
- Keep a `backgrounded` flag **separate** from the player's pause (like the remap window's
  `paused_before`), so a paused game stays paused and no "Paused" notice fires.
- On resume, `reset_pacing()` so the hidden time isn't run as a catch-up burst.
- Setting `[video] pause_when_hidden = true`; also stops a minimized desktop window burning CPU.
- Consider silencing/stopping the audio stream while hidden.

## Mobile UI

The principle (Delta, mGBA, PPSSPP converge here): **the game is the only permanent chrome**;
everything else is one floating button plus gestures. No persistent menu bar.

**Boot (no text landing).** The wasm embeds a placeholder ROM (`ppu-hello.gba`) and runs it
immediately. At deploy time a `default.gba` next to the page (`main.js` fetches it, `cache:
"no-cache"`) replaces the placeholder — one file, no rebuild. The user's own ROMs come from a
small corner **Open ROM** label (`<label for="rom">`, safe-area inset, always available): a real
label so the browser opens the picker natively, since Safari blocks a programmatic `.click()` on a
hidden input. On the web the desktop menu's **Open ROM** is left out and `Ctrl+O` unbound
(`Action::OpenRom` is `web_unavailable`), so the corner label is the single web entry point. A
"Recent" list is still open, and needs `WebStore`.

**Playing.** Full-bleed picture + reserved control bands + one floating menu button (translucent,
auto-fading) and a pause button, both inset by `env(safe-area-inset-*)`:

```
 (☰)                              (☰)
         [ screen ]                L                                 R
                                   ┌───┐          A
 (D-pad)        A   B              │D  │  [ screen ]   B
          SEL  STA                 └───┘          SEL STA
```

**Menu bottom sheet (tap ☰).** Thumb-reachable, big rows, game paused behind a dim:

```
 Open ROM…
 Save state ▸        Load state ▸
 Reset     Rewind    Fast-forward
 Mute      Volume ▸
 Settings ▸
```

**Diagnostics (swipe down from the top edge).** The "full debug" surface: FPS overlay,
`missing_hardware`, layer toggles, screenshot/report, performance knobs. A top-edge swipe avoids
iOS's left-edge back gesture and doesn't collide with the D-pad.

**Rules:** primary controls in the bottom corners (≥ 44 pt / 48 dp); translucent with press
feedback; one gesture, one meaning; opening a sheet pauses and restores; auto-hide chrome; optional
haptics and an immersive-fullscreen prompt.

Cheap because it reuses what exists: the sheet is a touch-sized `menubar` over the same `Action`
set (`checked()` for toggle state, `apply()` to run), the pause/restore pattern is the remap
window's, the layout split places the bands, and web-unavailable actions are already filtered.

## Storage, build, audio

- **Static dump.** No bundler; `web/build.sh` builds the `wasm-release` profile, runs
  `wasm-bindgen --target web`, then `wasm-opt -O3` if present. `pkg/` is git-ignored.
- **Renderer: `glow`, not wgpu.** wgpu's WebGL fallback hard-crashed Firefox; the wasm target uses
  `glow` (native keeps wgpu), via per-target `eframe` features. `on_exit` is target-conditional.
- **Storage.** `store::WebStore` (IndexedDB, via a small `inline_js` module, no bundler): the
  whole store is an in-memory map hydrated in `WebHandle::start` (async) with `Store`'s
  synchronous `load`/`save` reading it, and `save` persisting in the background (`spawn_local`).
  Keys are the path's text (`config.toml`, `games.toml`, `game.sav`, …). The web entry reads
  `config.toml`/`games.toml` from it (`Config::parse_web` merges onto the **web** defaults, so a
  stored file doesn't re-bind the browser-meaningless actions). A storage failure leaves an empty
  store, not a dead app.
- **Audio.** `cpal`'s Web Audio backend is behind its **`wasm-bindgen` feature** (without it cpal
  is a silent `NullHost` on wasm) — enabled for the wasm target only. The frontend starts the sink
  lazily on the **first user gesture** (`should_start_web_audio`), because the browser keeps the
  `AudioContext` suspended until one; eframe runs `logic` **synchronously inside pointer/key
  handlers**, so cpal's `ctx.resume()` lands within the gesture. Native starts at construction.
  The same path serves desktop-browser and mobile-browser.

## Order of work

0. ~~**Pause when hidden** (default on)~~ — **done**: `Emulator::backgrounded` reads
   `ViewportInfo::visible()`, and `logic` runs nothing while hidden (config `video.pause_when_hidden`).
1. ~~**Default ROM + `<input type=file>` → `WebHandle::open_rom`** (size-checked)~~ — **done**:
   the wasm embeds a placeholder ROM (`ppu-hello.gba`) and boots into it; `main.js` fetches
   `./default.gba` **next to the page** (not the wasm) and swaps it in when present, so a real
   default ROM is deployed by dropping one file, no rebuild. A small `<label for="rom">`
   **Open ROM** button (corner, safe-area inset) lets the user load their own; `main.js` checks
   `File.size` before reading and calls `WebHandle::open_rom`, which the app polls in `logic`.
2. ~~**☰ → bottom sheet**~~ — **done** (first cut): a floating **Menu** button (top-center) opens
   a bottom `Area` sheet over the same `Action`s, touch-sized, with toggle state; opening pauses
   the game (`sync_sheet_pause`). Currently Reset, fast-forward, slow motion, rewind on/off, mute,
   volume; save-state slots and settings rows still to come.
3. ~~**Bug report capture**~~ — **done** (native): the always-on bounded input log + the coarse
   anchor ring (`[report]`, on by default), and `Action::Report` writing the state+replay pair, a
   PNG and a minimal manifest through the `Store`. The touch sheet and menu have the row. Web
   submission (download/export, or an ingest endpoint) is still to come, gated on `WebStore`. The
   interactive diagnostics sheet is **dropped** in favour of capture.
4. **Polish** — safe areas, auto-hide chrome, haptics, recent-ROMs (needs `WebStore`), fill scaling.
5. **Storage + audio** — `WebStore` (config/saves/states), then the Web Audio path.

## Open

- **Persist the ROM** for resume / a recent list? (Recommend opt-in, off by default.)
- **Menu gesture model**: floating ☰ + top-edge swipe (above), or something else.
- **`missing_hardware` in reports** (`design/report.md`) — the interactive diagnostics sheet is
  dropped; capture is the goal.
- **Auto-capture on panic** (report.md phase 5) — a crash on a phone becomes a replayable report.
- **Fuzz test** for the ROM/BIOS/save parsing boundary.
