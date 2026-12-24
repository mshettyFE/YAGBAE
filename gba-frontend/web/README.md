# Web frontend (display spike)

The wasm build of the frontend, run in a browser by `eframe`'s `WebRunner`. This is a spike:
it embeds a visual test ROM (`ppu-hello.gba`, which draws "Hello world!") so the browser shows
pixels with no file picker, storage or audio yet — but it does have the **touch-controls** layer
and the **desktop/touch layout** split.

## Prerequisites

- The wasm target: `rustup target add wasm32-unknown-unknown`
- A `wasm-bindgen` CLI matching the `wasm-bindgen` crate version:
  `cargo install wasm-bindgen-cli --version 0.2.130`
- Optional: binaryen's `wasm-opt` on `PATH` (from a [binaryen release](https://github.com/WebAssembly/binaryen/releases),
  or `apt install binaryen`). `build.sh` uses it when present to shrink and speed up the wasm.

## Build and run

```sh
gba-frontend/web/build.sh   # cargo build + wasm-bindgen into ./pkg
gba-frontend/web/serve.sh   # http://localhost:8000
```

Open <http://localhost:8000> and you should see "Hello world!". The browser console (and the
page, on failure) shows errors.

## Forcing the layout

The layout is picked from the device on the fly (a coarse pointer / touch points → the touch
layout; otherwise desktop). To try the touch layout from a desktop browser, override it with a
URL parameter:

| URL | Layout |
|---|---|
| `?touch` or `?touch=1` | touch (reserved bottom band / side gutters, or an overlay) |
| `?touch=0` | desktop (menu bar + keyboard) |
| `?layout=touch` / `?layout=desktop` | the same, spelled out |

Resize the window with the touch layout forced to watch it swap between a reserved band and an
overlay, and between bottom and side placement.

### Trying the touch controls on a desktop

The controls read real `egui::Event::Touch`es (multi-touch), and fall back to the **desktop mouse
as one finger** when no touch arrives — so with `?touch` you can click/press the D-pad, A/B, L/R
and Start/Select and see them light up. Dragging across the D-pad slides the press; dragging off
releases it. A real multi-touch finger combination needs a touch device or a tool that can
synthesize several `TouchEvent`s.

## Web keybindings

The browser build starts from the native defaults, then `Config::web_default()` **unbinds** the
actions that have no place on the web, and the rebind path refuses them:

- `Quit`, `Fullscreen` — window commands eframe's web backend ignores (`Window.close` can't close
a tab; fullscreen would need the Fullscreen API);
- `ScaleUp` / `ScaleDown` — the browser owns zoom, and the canvas fills the viewport;
- `Screenshot`, `Dump`, `ReplayRecord`, save/load state — they write host files, and the web has
  no file model yet (save states return once browser storage and export exist);
- `TimelineToggle`, `ToggleLayer`, `Overlay`, `FrameAdvance` — debug tooling, and the web build is
  for playing.

Everything else (fast-forward, pause, reset, slow motion, rewind, mute, volume, open ROM) keeps
its native binding. The actions still appear in the menu (just unbound); hiding them there is a
separate step.

## Renderer: glow, not wgpu

The wasm build uses eframe's **glow** (plain WebGL) backend (wgpu's WebGL fallback hard-crashed Firefox). 
