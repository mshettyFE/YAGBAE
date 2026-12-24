# YAGBAE

## What's here

| Crate | What it is |
|---|---|
| `yagbae-core` | The emulator guts |
| `yagbae-frontend` | The playable app, as a native desktop binary and a browser build. |
| `yagbae-headless` | A windowless runner driven over GDB's Remote Serial Protocol. |

## Building

```sh
cargo build --workspace
cargo test  --workspace
```

The native frontend needs the audio/GUI system libraries: ALSA on Linux
(`sudo apt install pkg-config libasound2-dev` and the usual X11/Wayland dev packages), nothing
extra on macOS/Windows (I'm using cross platform libraries, but I dont have a box with either OS, so LMK if you need more deps on those platforms).

## Running

### Native

```sh
cargo run --profile play -p yagbae-frontend -- path/to/game.gba

# Write a default configuration (and exit):
cargo run -p yagbae-frontend -- --write-config
```

Default keyboard bindings (rebindable in-app via **Input ▸ Remap keys…**):

| GBA | Key | | GBA | Key |
|---|---|---|---|---|
| D-pad | Arrow keys | | A / B | X / Z |
| L / R | A / S | | Start / Select | Enter / Backspace |

Common hotkeys: `Tab` fast-forward (hold), `P` pause, `Ctrl+R` reset, `Ctrl+O` open ROM,
`` ` `` rewind (hold), `Ctrl+S` / `Ctrl+L` quick save/load, `F12` screenshot, `Shift+B` report a
bug, `F11` fullscreen, `M` mute, `Ctrl+Q` quit. See the menus and the config file for the rest.

### Web

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130   # must match the wasm-bindgen crate
yagbae-frontend/web/build.sh                          # cargo build + wasm-bindgen into ./pkg
yagbae-frontend/web/serve.sh                          # http://localhost:8000
```

Optional: `wasm-opt` on `PATH` for a smaller/faster wasm — from a
[binaryen release](https://github.com/WebAssembly/binaryen/releases), `apt install binaryen`, or
`cargo install wasm-opt --locked` (builds Binaryen from source; needs a C++20 compiler). Deploy a
`default.gba` next to the page to boot straight into a
game; otherwise use the **Open ROM** button.

### Headless (GDB stub)

```sh
yagbae-headless path/to/game.gba          
# In GDB:
#   target remote | yagbae-headless game.gba
#   monitor help
```

Useful flags: `--bios FILE`, `--no-bios`, `--boot` (let the BIOS boot the ROM), `--save FILE`,
`--rtc YYYY-MM-DDTHH:MM:SS`, `--dir DIR` (where `shot`, `save` and `replay` read/write).

## Status and known gaps

The core is mostly feature-complete. noticable gaps:

- **Serial / link port** is a stub — the link cable is a non-goal, but games that poll SIO and
  wait for a peer will stall.
- **No in-app settings editor** — configuration is a hand-edited file.
- **Export/import and bug-report download/submit** aren't wired to a UI yet (the file format is
  done).

## Licence

MIT — see [`LICENSE`](LICENSE).

The built-in BIOS is the [Cult-of-GBA BIOS](https://github.com/Cult-of-GBA/BIOS) (MIT)
The test ROMs under `yagbae-core/tests/roms/` are from [jsmolka/gba-tests](https://github.com/jsmolka/gba-tests) (MIT)
The bundled UI fonts (via `eframe`/`epaint`) are Ubuntu-Light under the Ubuntu Font Licence 1.0 and Hack under the SIL Open Font License 1.1
