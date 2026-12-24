# Debugger

How a person, a script or an AI agent debugs the emulator. The core side, what the emulator
exposes (snapshots, breakpoints, watchpoints, the timeline, the profile), is `debugging.md`
and mostly done, and save states are built (`savestate.md`); the layers on top — the headless
runner, input logs — are built (below).

## The pieces

| Piece | What | Where |
|---|---|---|
| The core's Rust API | the operations: `run`, `peek`, `set_keys`, snapshots, the timeline, `machine` / `save_state` | `debugging.md`, `savestate.md`, done |
| **The headless runner** | an RSP stub over stdin/stdout, with monitor commands for the rest; driven by a small Python client | `headless.md` |
| **Input logs** | data: the buttons held each frame, from a known start | below |
| **The timeline toggle** | tracing on and off in the frontend, and a dump | below |

**No frontend console panel.** The runner is the debugger's interface: the same command set in
a window would be less scriptable for no new reach. Debugging a *live*, pictured session, if
ever wanted, is the frontend **serving RSP** (`frontend.md`, step 6), so GDB or the client
attaches to the running game — not a second command set. Input logs + save states already cover
"reproduce it headlessly".

**No general-purpose language** (Lua, as TAS tools use, was considered): a Turing-complete
interface is far more capability than debugging needs, and hard to bound once a tool like it
is trusted. The runner is a fixed set of commands; loops and decisions belong to whatever
drives it. The web build has none of it (`frontend.md`, step 7): it's for playing.

## Why text first

- **Anyone can read it and drive it**: a person, a script, an agent. A transcript can be pasted,
  diffed and searched, where a screenshot of a GUI can't.
- **Determinism makes diffs meaningful.** The same ROM, inputs and commands give the same
  output, so a debugging session is a **reproducible bug report**, and can be a **test**.
- **The core already prints as text**: timeline entries (`Display`), the profile.

Pictures only where text can't do the job, as files: the runner's `shot` writes a PNG.

## How it's used today, and what that shows

Debugging has so far meant the Rust API **inside tests**: `Gba::boot`, breakpoints, `peek32`,
`cpu_state()`, the timeline. It works (the BIOS boot equivalence check found two `skip_bios`
gaps and a BIOS bug that way), but every question costs writing a test and compiling it.

Running the mGBA suite went through a scratch runner (a script of `wait`, `press`, `shot`,
`text`). What it showed:

- **Looking was the valuable part**: the background's tile map read as text turned dozens of
  screenshots into one grep.
- **Loops lived outside**: shell and Python generated the scripts.
- **What it lacked was reacting**: a fixed script can't say "press Down until the cursor is
  there", so every question booted from scratch. Hence a live protocol, and stop conditions
  checked inside the runner.

## Input logs

The buttons held, and when — from a start state the player captures. A player turns recording on,
plays until the bug, and sends two files — the log and the state it began from — so the developer
loads the state and replays the actions, skipping the boot.

- **Cycle-stamped changes, not per-frame samples.** The log records the held GBA buttons at
  each *change*, stamped with the emulated cycle it happened on (the core's `scheduler.now`).
  The keypad is a live register, so a game can see a change mid-frame (a busy-loop poll, an
  HBlank handler, the keypad IRQ), and the runner sets keys between steps; per-frame input is
  just the case where changes happen to land on frame boundaries. A held set that lasts is one
  long gap; dense TAS input is many short ones.
- **Deltas, so size tracks changes, not frames.** Each stamp is the gap since the previous
  change, not an absolute cycle, so a human run (a few presses a second) stays small and a
  frame-perfect one is about a line a frame. Only changes are written; the held set persists
  between them.
- **Determinism.** The core has no host time (the RTC counts emulated cycles), so the same
  start and inputs give the same run. A change lands on a step boundary, where `now` is defined,
  so replay stops at the same one. The log is one continuous run from the paired state, and
  can't contain a mid-log state load (that rolls `now` back).
- **A paired start state.** Turning recording on captures the machine (`save_state`) and logs
  from its cycle; the state travels beside the log as `<name>.state`. `save_state` already
  embeds the ROM and BIOS identity and the whole machine (backup, RTC/GPIO included), and
  `load_state` checks ROM and BIOS — so the state pins the start. The header needs only the
  state's CRC-32 (that the pair matches) and the game code (for a human).
- **No checkpoints.** A cyclic hash of the machine was considered as a regression tripwire and
  left out: `save_state` includes internal state (the scheduler queue, bus latches, device
  command state), so a behaviour-preserving refactor flips the hash — a brittle golden blob,
  where the project's point is that text diffs are meaningful (`debugging.md`, "Why text
  first") — and the hash says *that* a run changed, never why. A tripwire, if wanted, should
  compare observable output (the timeline, the screen), which is robust and points at the cause.
- **Plain text**, so a person or an agent can read, write and diff one: a header, then
  `+<cycles> <held buttons>` per change (`-` for none).

  ```
  rom crc32=… code=BPEE
  state crc32=…
  end 90000000
  ---
  84268800 -              # the captured state's cycle
  +280896  A
  +16      A+B            # sub-frame: 16 cycles later
  +561776  -
  ```

- **Recording, on request.** "Turn on replay" captures the state and starts the log in one
  action (a separate "make a savestate" is one action too many); play on until the bug, then
  the same action writes the pair. An input change is rare, so the log stays small. Written
  through the frontend's `Store`, so the web build records too. Bound to the `replay` action
  (`F7` by default in `[input.hotkeys]`), which captures in one press and writes in the next.
  The log is the `Gba`'s (`Gba::start_recording` / `stop_recording`), appended by `set_keys`
  from the same place the timeline's `input` ring is; the frontend's `Recording` keeps only the
  start state and the header.
- **Replay** in the runner: a `replay <name>` monitor command. It loads `<name>.state` (checked
  against the header's `state crc32=`), attaches the log, and runs to the recording's `end` (or
  the last change), applying each change as its cycle comes; breakpoints, watchpoints and `0x03`
  still stop it, and it ends with a stop line.

## The timeline toggle

The core records the timeline on request (`enable_timeline`, `disable_timeline`). The
frontend (**done**):

- **A setting**, `[debug]` in `config.toml`: `on` (record from start-up) and `[debug.timeline]`
  with each ring's size (the core's defaults unless overridden, each at least 1).
- **The `timeline` action** (`Shift+T`): turn tracing on (with the configured rings) or off while
  running.
- **The `dump` action** (`Shift+D`): write `<name>.timeline` (`Gba::timeline_dump`, the merged
  view with each ring's coverage) and, when a replay is being recorded, the
  `<name>.replay`/`<name>.state` pair, for the runner to replay and for reading.

## Order of work

1. **The headless runner** — **done** (`headless.md`): the stub's packets, every monitor command,
   and the small Python client (`tools/yagbae_rsp.py`), which is also the stub's integration test.
2. **The mGBA suite as a regression baseline**: its current scores and failing entries checked
   in, a test that runs it through the runner and compares.
3. **The timeline toggle and dump** — **done**: `[debug]` (`on`, `[debug.timeline]`), and the
   `timeline` and `dump` actions writing `<name>.timeline` (and a recording's pair).
4. **Input logs** — **done** (`yagbae-core/src/input_log.rs`, `yagbae-core/src/replay.rs`,
   `yagbae-frontend/src/session.rs`, `yagbae-headless/src/executor.rs`): `InputLog::record` and the
   cycle-stamped text form, attached to a console with `Gba::attach_input` so the run loop
   applies each change as it reaches the cycle — breakpoints and watchpoints still stop and
   resume. `Gba::start_recording` seeds the log with the keys held and `set_keys` appends each
   change once (the same change it records to the timeline's `input` ring); `stop_recording`
   returns it. `Recording` keeps the start state and header; `file(&log)` and `state` are the
   pair, written by the `replay` action (`F7` by default in `[input.hotkeys]`; `frontend.md`,
   step 3). `replay` loads a pair and runs it to the recording's end.
5. **Save states on disk** — **done** (`savestate.md`): `Gba::save_state` / `load_state`, and
   the runner's `state save` / `state load` slots. A log's start state is the frontend's
   `.state` file, seen through the same form.

## Open

- Whether to translate to BizHawk's input log. Its GBA movies are per-frame; our cycle stamps
  are finer, so exchange is a mapping (coarsen to whole frames) rather than a shared layout.
- Running with the official BIOS (a dump from the user's console), to separate real failures
  from Cult-of-GBA differences in the suites.
