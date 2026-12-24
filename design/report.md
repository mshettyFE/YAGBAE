# Bug reports

How a player hands off a bug so it can be reproduced. The core is deterministic: a start state
plus an input log plus an end cycle reconstructs a run exactly, and the headless runner already
knows how to consume that (`headless.md`: `replay`, `state`, `timeline`, `shot`, `device`). So a
bug report is not a new debugging world — it is **the `<name>.state` + `<name>.replay` pair the
`ReplayRecord` action already writes, wrapped in a manifest with the context to know what "wrong"
means and whether the run can even be rebuilt**. This note designs the capture side (what the
frontend records and hands over); the runner side extends `replay` (`headless.md`).

The need the manual record doesn't meet: a player hits a bug *now* and never anticipated it, so
"turn on replay first" (`debugger.md`) misses it. The feature that closes that is a **trailing
window** — a rolling input log paired with coarse machine anchors — so a one-press report can
reach back before the bug. See "The capture problem" below.

## Status

| # | Piece | State |
|---|---|---|
| 1 | The reproduction pair (`save_state` + `InputLog` + `end`) | **done** (`debugger.md`, `savestate.md`): the `ReplayRecord` action, the runner's `replay` |
| 2 | A bounded, always-on input log + a coarse anchor ring (the trailing window) | **done**: `Gba::history` (`input_since`/`trim_history`), `InputLog::since`/`trim`, `session::Anchors`, `[report]` (on by default) |
| 3 | The capture action, the manifest, the screenshot | **done** (minimal, native): `Action::Report` writes the pair + PNG + a minimal manifest through the `Store`; notes, `missing_hardware`, the timeline option and export are still to come |
| 4 | The runner's `report` / `report check` | not started |
| 5 | A single-file bundle (for sharing) | deferred (see "Shape") |
| 6 | The web export path | deferred (needs the browser `Store`, `frontend.md` step 7) |

## What a report is

A run is a function of `build(ROM, BIOS, backup, RTC)` and the input applied at each cycle, and
nothing else — no host time (the RTC counts emulated cycles, `cartridge.md`), no wall-clock. So
reproduction needs exactly:

- **a start state** (`Gba::save_state`, `savestate.md`) — the machine mid-game, including the
  backup chip's contents, the RTC's time, and the timing/rendering modes. It also embeds the ROM
  and BIOS identity, so `load_state` refuses a mismatched setup rather than silently diverging;
- **an input log** (`InputLog`) — the buttons held at each change, cycle-stamped, from the state's
  cycle to the end (`debugger.md`);
- **an end cycle** where the bug is visible (`Replay.end`).

Everything else is context: it says whether the reproduction is trustworthy and what the
developer should be looking at.

## What it carries

| Piece | Why | Where it comes from |
|---|---|---|
| ROM identity (`crc32`, game code, name) | a commercial ROM can't be redistributed; the identity pins the game | `Replay`'s header, already |
| BIOS identity (kind + crc) | a dump the developer lacks makes the state unloadable | the state header, already |
| **Start state** | pins ROM/BIOS, the backup, the RTC, the modes | `Gba::save_state` |
| **Input log** | the run's input side | `Gba::recording` / `start_recording` |
| **End cycle** | stop at the bug, not past it | `Replay.end` |
| Backup type / RTC / per-game override | build inputs that aren't the ROM | in the state; also `games.toml` |
| Emulator version + build | a report is tied to a build; a fix moves timing | new |
| View toggles, display configuration | they change the *picture*, not the core state | `Gba::set_layer_hidden`, the config |
| Notes ("expected vs actual", steps) | the human half | new |
| Screenshot | visual bugs | the frontend's PNG encoder |
| Timeline (optional) | "how did it get here"; the trace of the run-up | `Gba::timeline_dump` |
| `missing_hardware()` view | often *is* the cause: the IO the game touched that no device implements | `Gba::missing_hardware` |

The first three again are the reproduction and are **always** present; the rest is context and
may be large, so it is opt-in or capped.

## The capture problem: a trailing window

The manual `ReplayRecord` captures a start *when pressed*, so it only works if the player
anticipated the bug. To report a bug seen *now*, the recorder must already have the recent past.
Two pieces, at very different costs:

- **The input log: cheap, always on.** A change is a cycle and a button word, appended only when
  the held set changes (`debugger.md`, "Input changes"). Even an hour of play is a few KB. The
  core already appends on `set_keys`; it becomes a **bounded** buffer: changes older than the
  window are dropped from the front (`InputLog` gains a trim, and the storage a front).
- **Anchors: about 400–520 KB each, taken coarsely.** A machine state can't be recovered from the
  future, so anchors are taken *proactively* on a spacing, and a small ring covers the window.
  For a **30 s window at a 5 s spacing**, ~7 anchors and about **2.8 MB**, with one `save_state`
  encode every 5 s. That is negligible next to rewind, which snapshots every 2 frames (30×/s,
  30 MB) — which is why rewind defaults off (`frontend.md`) and this need not.

On capture, pick the **oldest anchor** in the ring and slice the log from its cycle to now. The
anchor is a full `save_state`, so it is drop-in for the runner's `replay`; the log is trimmed so
its first line is the held set at or before that cycle.

**Where each half lives.** The bounded always-on log is the **core**'s (`Gba` already owns input
recording); the anchor ring and the pairing are the **frontend**'s policy, where `Rewind` already
lives (`session.rs`). The ring is the same shape as `Rewind` with a different spacing; a later
optimisation could share one ring, keeping `MachineState` clones and encoding only the chosen
anchor — but a `save_state` is only a small header larger, so v1 stores bytes.

The window is **opt-in but recommended on** (`[report]`, below): unlike rewind its cost is small
enough to default on, and a report with no window is worthless. `0` turns it off.

## Shape: sibling files first

Two shapes for what reaches the developer:

- **Sibling files + a TOML manifest** (v1). Reuse `<name>.state` and `<name>.replay`; add
  `<name>.report.toml` (the manifest), `<name>.png` (the screenshot) and optionally
  `<name>.timeline`. No new format machinery, everything but the state and the picture is text,
  and it matches the project's configuration files (`config.toml`, `games.toml`) and its
  text-first bent (`debugger.md`, "Why text first"). Sharing means sending the files, or zipping
  them.
- **One opaque file** (`.gbreport`, a CBOR item through the existing `ciborium`, or a zip/tar) —
  one thing to send, worse to inspect, and the runner must unpack it. Worth it only once the
  audience is people who won't handle a handful of files.

The choice is the **audience**: a personal developer can take siblings; external testers want a
bundle. **Start with siblings** and add a bundle (and its runner unpacking) only when external
sharing is real. The web export, whichever shape, is gated on the browser `Store`
(`frontend.md`, step 7) actually being able to hand bytes to a download.

## The manifest

`<name>.report.toml`, plain and hand-editable, alongside the pair:

```toml
format = 1
created = "2026-01-02T03:04:05Z"
emulator = "0.1.0"          # + build/commit if available

[rom]
name = "game.gba"
crc32 = "12345678"
code = "BPEE"
embedded = false            # the ROM bytes, only when redistributable (homebrew)

[bios]
kind = "built-in"           # none | built-in | dump
crc32 = "9abcdef0"

[end]
cycle = 84268800

[config]                    # what shaped the build and the picture
backup_type = "flash128k"
rtc = true
layers = ["bg0", "bg1", "bg2", "bg3", "obj"]   # the ones shown
colour_correction = false

[missing_hardware]          # from Gba::missing_hardware, when the profile ran
# 0x0400006c  half  write  x12

[notes]
title = ""
expected = ""
actual = ""
```

The state and the replay remain the machine-readable reproduction; the manifest is for the human
and for the runner's `report` command to apply the non-machine context (view toggles, notes).

## Capture UX

- **`[report]`** in `config.toml`: `window` seconds (30; 0 = off), `anchor` seconds (5),
  `screenshot` (true), `timeline` (false), `rom` (false; embed only a redistributable ROM),
  `notes` (true; prompt).
- **`Action::Report`** (`Shift+B`, say; all the F keys are taken, `frontend.md`): take the
  screenshot, build a `Recording` from the oldest anchor with `end = cycles()`, gather the
  manifest, optionally open a small notes window (like the remap window), write everything
  through the `Store`, and leave a **notice** with the path (`frontend.md`, step 3).
- **No window**: refuse with a notice (never a silent forward-only capture that won't reproduce
  the bug), or offer a save-state slot as the start.
- **Invalidation**: `load_state`, reset, rewind, and Open ROM clear the anchor ring and the log —
  they already drop `recording` and clear `Rewind`; the new state joins them.

## The runner side

- **`replay <name>`** stays as it is (`headless.md`).
- **`report <name>`**: read `<dir>/<name>.report.toml`, print it as text, apply the context the
  runner can (the view toggles, cap the timeline), then run exactly as `replay` does.
- **`report check`**: replay to `end`, `shot` the frame, and diff it against the bundled
  `<name>.png` — a report becomes a **regression test**, and a mismatch is a report the current
  build no longer reproduces. This is the payoff of capturing the picture.
- Extend `help`, the tests and `tools/yagbae_rsp.py` for the new command.

## Fidelity and caveats

- **The picture isn't the machine.** Hidden layers (and, later, colour correction) change what is
  drawn but not the core state, so a `report check` screenshot differs unless the toggles are
  recorded and reapplied. The manifest records them; `Gba::set_layer_hidden` already exists, and
  the runner needs a monitor command to set them (a small addition).
- **The BIOS can block reconstruction.** A state made under an official dump refuses to load
  without that same dump. Record the kind and CRC and say so in the manifest; **never embed the
  BIOS** (Nintendo's, not ours to ship). The built-in Cult-of-GBA BIOS has none of this problem.
- **A report is tied to a build.** Bug fixes move timing, so an old report may no longer
  reproduce. The emulator version pins the build; a `report check` mismatch is the tripwire that
  says so, and the screenshot is the expected output to compare.
- **Redistribution.** The reproduction references a commercial ROM by identity; only a
  redistributable (homebrew) ROM is ever embedded, and only when the user asks.

## What makes a report worth more

- **Auto-capture on a frontend panic.** A crash is the strongest bug and needs no foresight:
  catch it at the `App::update` boundary, take the last frame's state and the log, and write a
  report with the panic text. Phase 5.
- **Reuse the headless test harness.** The ROM harness already dumps the timeline on failure
  (`debugging.md`); emitting a report-shaped artifact there turns a failing test into the same
  handoff the frontend produces.
- **`missing_hardware()` in the manifest** (`debugging.md`, `frontend.md` Open): a report is the
  natural place to finally report the profile, and it often names the cause outright.

## Order of work

1. **A bounded, always-on input log** (`yagbae-core`): `InputLog` gains a trim and the recording a
   front; tests for the window.
2. **The anchor ring and the capture action** (`yagbae-frontend`): a coarse `save_state` ring beside
   `Rewind`, `[report]`, `Action::Report`, writing the existing pair + screenshot + manifest
   (siblings).
3. **The runner**: `report` and `report check`; the monitor command for the view toggles; help,
   tests, the Python client.
4. **Context and notes**: the notes window, the view toggles and display config in the manifest,
   the timeline option, `missing_hardware`.
5. **Auto-capture on panic**; the harness emits a report on failure.
6. **Sharing**: a single-file bundle and its unpacking; the web export (behind the browser
   `Store`).
7. **Later**: compression of the state (a state is mostly memory, `savestate.md`), and possibly
   one shared snapshot ring for rewind and reports.

## Open

- **Audience**: just the developer, or external testers? It decides whether the bundle and the
  web export are needed at all, or siblings suffice.
- **Default on?** The rolling window costs ~3 MB and a `save_state` every few seconds — small
  enough to default on, where rewind defaults off. Whether the project wants anything recording
  by default is the question.
- **Notes**: a small prompt window, or write immediately and let the manifest be edited after.
- **Auto-capture on panic** in the first cut or later.
- **Anchor memory**: whether to keep `MachineState` clones and encode only the chosen anchor, and
  whether rewind and reports should share a ring.
- **The bundle format** if external sharing arrives: zip/tar (standard, dependency) or CBOR
  (already a dependency, opaque).
