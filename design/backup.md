# Export / import (backup)

Getting a game's stored files out of the frontend, and back in. Two uses, one mechanism:

- **Save backup / restore.** Browser storage (IndexedDB) is per-origin and clearable, so a user who
  clears site data — or moves to another device — loses everything. Natively the files are already on
  disk, so this is mainly a web need.
- **Bug-report submission.** The same "make one file the user can download" step carries a report's
  `state` + `replay` + `png` + manifest for the email flow (`report.md`).

## Status

| Piece | State |
|---|---|
| The bundle format + validation (`store::bundle`) | **done** |
| `Paths::backup_keys`, `Emulator::export_backup` / `import_backup` | **done** |
| UI entries (menu / sheet) | **not started** |
| Native file IO (write / `rfd` pick) | **not started** |
| Web download / file-input bridge + JS | **not started** |

## The format (done)

`store/bundle.rs`: one **CBOR** item, flat and uncompressed:

```
{ magic: "GBAB", version: 1, files: { "<key>": <bytes>, … } }
```

- `export(store, keys) -> Vec<u8>` packs the stored keys (missing keys skipped);
- `import(store, keys, bytes) -> usize` writes them back.

`keys` is `Paths::backup_keys()` (`session.rs`): the save, the clock (if the game has an RTC), the
`state`/`replay`/`screenshot`/`timeline`/`report` files, and the nine `<rom>.ss<n>` slots with their
`.time` files. The format itself is agnostic — each entry is the same bytes the `Store` holds (the
core's `save_state`, the replay text, a PNG, …).

### Why not zip, and how it's kept safe

Import is **untrusted input**. A zip would bring zip-slip (paths), decompression bombs, symlinks, and
a big parser. This container avoids all of it by construction:

- **No paths or links** — entries are keys, and the importer accepts only the current game's own
  keys (`keys`), so nothing can be written outside the emulator's slots.
- **Flat, uncompressed** — no bombs; and `ciborium` pulls byte strings in `scratch`-sized chunks
  (it doesn't pre-allocate from a declared length), so a hostile item can't force a huge allocation.
- **Caps** — the raw input, the entry count, and the summed entry sizes, plus a fixed magic/version.
- **All-or-nothing** — every entry is validated before any is written, so a half-bad bundle leaves
  the store untouched.
- **Second layer** — a restored state still has to pass `save.rs`'s checks (magic, version, ROM CRC,
  BIOS kind + CRC) and a save is clamped to its chip; so a valid bundle with junk inside is refused.

## The wiring

The format and the two `Emulator` methods exist and are tested; what's left is the platform glue and
the UI. The shape mirrors the ROM picker, which already has a native path (`rfd` via `rom_dialog`)
and a web path (a hidden `<input>` + a pending slot handed to `WebHandle::open_rom`).

### 1. Platform hooks on `Setup`

So the shared `app.rs` never calls platform code directly:

- **Export sink** — a `save_file` on `Setup`: `Box<dyn Fn(&str, &[u8]) -> Result<(), String>>`.
  Native: write beside the save. Web: a `Blob` download. `export_backup()` calls it.
- **Import source** — reuse the ROM picker's two mechanisms: native a `backup_dialog:
  Option<RomDialog>` (rfd on a thread, polled in `logic`); web a pending slot
  (`Rc<RefCell<Option<Vec<u8>>>>`) that `WebHandle::import_backup(bytes)` fills, polled in `logic`
  like `web_rom`.

### 2. Native

- `File ▸ Export save…` → `export_backup()` → `save_file` writes e.g. `<rom>.bundle` beside the save;
  a notice with the path.
- `File ▸ Import save…` → `rfd` pick a `.bundle` → `import_backup(bytes)` → a notice with the count
  (or the error).

### 3. Web

- **Download**: a JS helper (`Blob` → `URL.createObjectURL` → `<a download>`), reached from Rust
  (a `module =` extern, like `store/web.js`) so the export sink can call it. A click-driven egui
  action works because `eframe` runs `logic` synchronously inside the pointer handler.
- **Import**: a hidden `<input type="file" accept="….bundle">`; on change, read the file and call
  `WebHandle::import_backup(bytes)`, which stashes it in the pending slot. Then `logic` imports it.
- `index.html` / `main.js`: the input and the change handler (and, if desired, import/export
  buttons), alongside the existing ROM input.

### 4. UI

- Menu: `File ▸ Export save…` / `Import save…` (a `MenuClicks` flag each, like `Save states…`).
- Touch: rows in the ☰ sheet (direct buttons, like "Save states" / "About").
- **Confirm import?** It overwrites the current game's slots. Given the panel's no-confirm direction,
  the safe default is to import into a *fresh* state or to warn — decide below.

## Open

- **Extension / name**: `<rom>.bundle`? `.gbab`? A suggested name for the web download.
- **All-data backup**: currently per-game. "Back up everything" (config, `games.toml`, every game)
  needs the `Store` to enumerate keys — add `keys()` / `remove()` to the trait (`WebStore` already has
  the map; native `Files` would scan a directory).
- **Import overwrite**: silently replace the game's files, or confirm / import into spare slots?
- **The report email flow** (`report.md`): `Action::Report` un-gated on web, producing this bundle and
  a `mailto:`; the runner then needs to unpack the bundle (a `report`/`unpack` command) to get the
  `state` + `replay`.
