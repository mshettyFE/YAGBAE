# Go Public — checklist

What's left before this repository is made public. Gathered from the tree (`design/status.md`,
the per-doc "Open" sections, and an inspection of what's tracked and missing). Split into
**blocking** (do first), **strongly recommended**, and **functional gaps to document** — plus a
final clean-clone verification.

Legend: `[ ]` to do, `[x]` done.

## Blocking

- [x] **Root `README.md`.** Added at the repo root. — only `yagbae-core/assets/README.md`,
      `yagbae-core/tests/roms/README.md`, and a stale `yagbae-frontend/web/README.md`. A visitor's first
      stop. Suggested outline:
  - What it is: an accurate, playable GBA emulator written from scratch in Rust.
  - Feature list (CPU/bus/cart/PPU/APU/DMA/timers/interrupts/BIOS, save states, rewind, debugger,
    headless runner, native + wasm frontend, web/mobile touch build).
  - Build & run: native (`cargo run --profile play -p yagbae-frontend -- <rom>`), headless
    (`yagbae-headless`), and web (`yagbae-frontend/web/build.sh` + `serve.sh`; needs `wasm-bindgen-cli`
    and optional `wasm-opt`).
  - Controls (keyboard + touch), where config lives (`config.toml`, `games.toml`).
  - A pointer to `design/` for the architecture docs.
  - Honest status + a **known-missing** section (see below).
  - Licence + third-party notices.
  - A screenshot or GIF (an emulator README without a picture is a hard sell).

- [x] **Root `LICENSE`.** Added — **MIT**, copyright "2026 Mihir Shetty". Mirrors every bundled
      third-party asset. *Change if you want a different licence/holder.* Third-party notices are
      reproduced in the README's Licence section (a separate `NOTICE` is optional):
  - `yagbae-core/assets/cult-of-gba-bios.bin` — Cult-of-GBA BIOS, MIT
    (`yagbae-core/assets/LICENSE-cult-of-gba-bios`).
  - `yagbae-core/tests/roms/*.gba` — jsmolka/gba-tests, MIT
    (`yagbae-core/tests/roms/LICENSE-gba-tests`).
  - Add a `NOTICE` (or a README section) reproducing both copyright notices, since MIT requires
    the notice to travel with the code.

- [x] **Dependency licence audit.** `deny.toml` added; `cargo deny check licenses` passes —
      no forced GPL/LGPL (the only mentions are OR-alternatives satisfied on the permissive
      side). The four `unmaintained` advisories (all transitive through `eframe`: `ttf-parser`,
      `zvariant`/`zbus_names`/`zvariant_derive`) are ignored with reasons until upstream bumps;
      the yanked `serde 1.0.229` was updated to 1.0.230. Font notices added to the README.

- [x] **Third-party ROM/BIOS boundary stated.** Stated in the README's Licence section. The tree is currently clean — only MIT test ROMs
      and the MIT Cult-of-GBA BIOS are tracked, no commercial content. Say so explicitly (e.g.
      "ships no commercial ROM/BIOS") and note that ROMs won't be accepted in issues/PRs.

- [x] **Fix the stale `yagbae-frontend/web/README.md`.** Opening, build/run and the web-keybinding
      bullet updated to the current state (storage, Web Audio, picker, save-state panel).

## Strongly recommended

- [ ] **CI.** No `.github/` exists. Add a minimal `build + test` workflow on the pinned toolchain
      (`rust-toolchain.toml`, edition 2024). Gate the wasm job separately (needs `wasm-bindgen-cli`,
      optional `wasm-opt`).
- [ ] **Tidy the unapplied stashes.** `git stash list` holds 10 entries, several clearly abandoned
      (names like "Vibed…"). Not published, but drop them so no half-baked work is carried into a
      public repo.
- [x] **Crate metadata.** `[workspace.package]` now has `license = "MIT"`; each crate inherits it
      and has a `description`. Still open: `repository` / `authors` (need the public URL).
- [x] **Repo/crate naming.** Renamed consistently to **YAGBAE**: crates/dirs `yagbae-core`,
      `yagbae-frontend`, `yagbae-headless`; product/config `yagbae` (display `YAGBAE`); the
      `YAGBAE_*` env vars (`YAGBAE_HEADLESS`, `YAGBAE_HEADLESS_FUZZ`, `YAGBAE_TOOLS`, `YAGBAE_ROM`)
      and the `tools/yagbae_rsp*.py` scripts. The remote is already `mshettyFE/YAGBAE`; only the
      local checkout directory (`GBA_Redux`) still differs (a GitHub-side rename if you want it to
      match).
- [x] **`.editorconfig`.** Added; `rustfmt.toml` deliberately not added (the code is hand-formatted
      and a config would reformat it).
- [ ] **Other community files:** `CONTRIBUTING.md`, issue/PR templates, `CODE_OF_CONDUCT.md`.

## Functional gaps to document (not blockers)

These are the first things a user will hit. Now summarised in the README's *Status and known gaps*
section; the items below are the full list, from `design/status.md`.

- [ ] **Serial / link port** is a stub; a transfer completes at once and nothing is attached. Link
      cable is a non-goal.
- [ ] **No in-app settings view** — configuration is a hand-edited `config.toml` / `games.toml`.
- [ ] **Export/import and bug-report download/submit** aren't wired — the `store::bundle` format is
      done; the native save/pick and web download/file-input glue isn't. (`design/backup.md`,
      `design/report.md`.)
- [ ] **PPU fine detail** is drawn but needs verification; no mGBA suite baseline checked in.
- [ ] **LCD colour correction** not started; colour-perfect output isn't claimed.
- [ ] **mGBA / BizHawk test baselines** and the ROM/BIOS/save parser **fuzz test** are open.
- [ ] **Rewind snapshots** are full clones (~0.5 MB each); a delta/compressed snapshot is planned.
- [ ] **Auto-capture on panic** and the runner's **`report` / `report check`** are not done.
- [ ] **JIT recompiler** is a stretch goal, not started.

## Final verification

- [ ] **Clean-clone build & test** — the first thing a visitor does. On a fresh checkout with the
      pinned toolchain:
  - [ ] `cargo test` across the workspace.
  - [ ] Native frontend builds and runs a homebrew ROM.
  - [ ] Headless runner works (`yagbae-headless`), and `tools/yagbae_rsp.py` runs (it has no README —
        consider adding one line on use).
  - [ ] Web build (`build.sh`) + `serve.sh` loads in a browser.
- [ ] Confirm `Cargo.lock` and `rust-toolchain.toml` are committed (they are) and `target/`,
      `scratch/`, and the generated `yagbae-frontend/web/pkg` stay ignored (they are).
