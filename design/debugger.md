# Debugger

The debugger a person (or a tool, or an AI agent) uses: commands in, text out. The core side,
what the emulator exposes for it (snapshots, breakpoints, watchpoints, the timeline, the
profile), is `debugging.md` and mostly done; this is the layer on top. Nothing here is built
yet.

## Why text first

- **Anyone can read it and drive it**: a person, a script, an agent. A transcript can be pasted,
  diffed and searched, where a screenshot of a GUI can't.
- **Determinism makes diffs meaningful.** The same ROM, inputs and commands give the same
  output, so a debugging session is a **reproducible bug report**, and can be a **test**: a
  command script plus its expected transcript.
- **Cheap, and runs everywhere**: a terminal, CI, a console panel in a GUI, the browser (WASM).
- **The core already prints as text**: timeline entries (`Display`), the disassembler, the
  profile. The debugger mostly wires commands to what exists.

Pictures only where text can't do the job (below, "Visual exceptions").

## How it's used today, and what that shows

Debugging this emulator has so far meant going through its Rust API **inside tests**:
`Gba::boot`, breakpoints, `peek32`, `cpu_state()`, the timeline. It works (the BIOS boot
equivalence check found two `skip_bios` gaps and a BIOS bug that way), but every question costs
writing a test and compiling it. Interactive questions ("what's in IWRAM now? step once, what
changed?") are what's missing.

For comparison, checking the BIOS's OAM bug in mGBA (`bios.md`) went through **mGBA's built-in
GDB stub** (`-g`), driven by a small Python client speaking the GDB remote serial protocol
directly (`?`, `m` reads in 64-byte chunks, a breakpoint at `0x0800_0000`, continue); not the
`gdb` program itself. Two lessons:

- **The protocol is easy to speak**: a short script drove a real emulator. A stub here would be
  similarly small.
- **It's an interface tools already speak**, so an agent or `gdb` can use it with no custom
  client. But it only knows the CPU and memory: the timeline, device snapshots, DMA and timer
  state and the profile, which are this project's strengths, aren't in GDB's vocabulary. So
  GDB is a second way in, not the main one.

## One command engine, several ways in

A crate (`gba-debug`, say) that takes a command line and returns text, owning a `Gba` and doing
no IO of its own: no terminal, no files except where a command names one. Then:

1. **A terminal REPL**: line editing, history. The main way in.
2. **Batch mode**: commands from a file (or stdin), output to stdout. For scripts, golden-
   transcript tests, agents.
3. **A console panel** in the GUI frontend, later: the same engine, native and in the browser.
4. **A GDB remote stub**, maybe later: lets `gdb` (an ARM build of it) debug homebrew at source
   level with its ELF's symbols. It maps nearly one to one onto the API: registers (`g`),
   memory (`m` / `M`), breakpoints (`Z0`), continue (`c`), step (`s`).

The engine keeps the debugger's own state (named save-state slots, the last snapshots for
`diff`, aliases) next to the `Gba`.

## Commands

Each is a thin wrapper over something the core already has.

| Command | What | Over |
|---|---|---|
| `run [n]`, `step [n]`, `frame`, `until <addr>` | run: n steps, a frame, to an address | `run`, `run_frame`, breakpoints |
| `break <addr>`, `watch r\|w\|rw <addr> [len]`, `delete …` | stop points | breakpoints, `Watchpoint` |
| `regs`, `cpu` | the registers; everything (banks, PSRs, pipeline) | `cpu_state` |
| `ppu`, `irq`, `timers`, `dma`, `keypad`, `sched`, `waits` | one device's snapshot | the `*_state()` getters |
| `diff` | what changed in the snapshots since the last stop | snapshots compare (`PartialEq`) |
| `x/<n><b\|h\|w> <addr>`, `poke <addr> <value>` | memory | `peek`, `poke` |
| `disasm <addr> [n]` | instructions | the disassembler |
| `timeline [n] [kind…]` | recent history, filtered by kind | the timeline |
| `profile`, `missing` | where time and accesses went; unimplemented hardware touched | the profile |
| `keys A Start …` | the keys held from now on | `set_keys` |
| `state save\|load <slot>` | snapshots of the whole machine | `Clone` on `Gba` |
| `dump screen\|tiles\|bg\|oam\|palette <file.png>` | pictures (below) | video memory, the frame |

Addresses accept the register names as symbols (`DISPCNT`, `IE`, …), so `x/1h DISPCNT` reads
the register by name.

## Output

- **One fact per line, stable formats**, so output diffs and greps. No colour codes unless the
  output is a terminal.
- **`diff` after a step** is the everyday view: only the registers and device fields that
  changed, as `name: old -> new`.
- **Machine-readable output** (`--json`) for tools and agents. The core stays dependency-free:
  the JSON is built in the debug crate (or by a `serde` feature on the core's state types,
  off by default).
- **Errors are text too**, on a line of their own, and batch mode exits non-zero on one, so a
  script fails loudly.

## Visual exceptions

Some things only make sense as pictures: the screen, VRAM tiles, background maps, sprites,
the palette, later audio waveforms. Text-first still: **render them to PNG files**
(`dump screen out.png`, `dump tiles 0 out.png`, `dump oam out.png`). A file can be opened by
anyone, handed to an agent, attached to a bug report, and needs no window. The GUI later shows
the same pictures as live panels, from the same rendering code.

The dumps double as the **PPU's first visual check**, before test ROMs: hand-built VRAM, a
dump, a look (`ppu.md`, "Equivalence testing": the pixel maths needs its own tests).

## The frontend, and the web

The debugger is independent of the frontend, but they meet in the console panel. Notes from
choosing a frontend, for when that happens:

- The core hands over its frame as 240 × 160 BGR555 (the palette's own format); converting to
  RGBA and any LCD colour correction are the frontend's.
- Chosen: **eframe (egui)** (`frontend.md`), one codebase for native and the browser (WASM);
  egui gives the console and the picture panels; cpal for audio, later (with a Web Audio
  backend).
- On the web: audio can't start without a user gesture; frame pacing (the GBA's ~59.73 frames a
  second against a 60 Hz display) is best driven by the audio buffer; ROMs and saves come and go
  as bytes (`Cartridge::with_save`, `Gba::save`, `cartridge.md`).

## Order of work

1. **The command engine, the REPL and batch mode.** Small, and useful at once, even before the
   PPU draws: the CPU, timers, DMA and keypad are all inspectable now. Golden-transcript tests
   for the commands themselves.
2. **The PNG dumps**, with the PPU, as its visual check.
3. **The GDB stub**, if homebrew debugging with symbols becomes interesting.
4. **The console panel**, with the GUI frontend.

## Open

- The command syntax in detail (gdb-like, or simpler); how addresses, ranges and symbols are
  written.
- Where PNG encoding comes from: a small dependency in the debug crate (the core stays without),
  or a hand-written minimal encoder (uncompressed PNG is simple).
- Whether batch mode's transcripts become the main way of writing integration tests, alongside
  the Rust tests.
