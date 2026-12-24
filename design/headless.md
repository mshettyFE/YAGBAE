# Headless runner: an RSP stub

A program that runs the core with no window, driven over the **GDB Remote Serial Protocol**
(RSP): for an agent or a script to reproduce and inspect a bug. What RSP already covers
(registers, memory, stepping, breakpoints, watchpoints) uses its standard packets; what's the
emulator's own (frames, buttons, the screen, the timeline) is **monitor commands**, RSP's
extension point (`qRcmd`). Native only. 

RSP is the common language of remote debugging: GDB, LLDB,
IDA, Ghidra and editor integrations speak it, and so do QEMU's, Dolphin's and mGBA's stubs. So:

- **The Python client** (below) is the main way in; the examples and tests should use it.
- **GDB or LLDB** work too, for source-level debugging of homebrew with an ELF's symbols: the
  stub stays standard, but nothing depends on them.

## Bounds

The interface is a **fixed set of commands**: RSP's packets below, and the monitor commands.
No variables, expressions, loops or callbacks; loops and decisions belong to whatever drives
it, under that driver's own permissions.

- **Reads** the files named on its command line (the ROM, the BIOS, a save), and bare file
  names (no `/`, no `..`) inside its directory.
- **Writes** only inside its directory, under bare file names (no `/`, no `..`).
- **No processes, no environment, no network.** RSP runs over stdin/stdout.

New abilities arrive as new monitor commands.

## Invocation

```
yagbae-headless <rom> [--bios <file> | --no-bios] [--boot] [--save <file>]
                   [--rtc <YYYY-MM-DDTHH:MM:SS>] [--dir <dir>]
```

| Option | Meaning | Default |
|---|---|---|
| `--bios` | the BIOS image | the built-in Cult-of-GBA BIOS |
| `--no-bios` | no BIOS (`Gba::new`) | |
| `--boot` | start at power-on and let the BIOS boot (`Gba::boot`) | start as the BIOS leaves things (`Gba::with_bios`) |
| `--save` | backup contents at power-on (`Cartridge::with_save`) | fresh |
| `--rtc` | enable the RTC, starting at this time (emulated time from then on) | no RTC |
| `--dir` | where the file commands find and write bare names (`shot`, `save`, `replay`); created on first use | `./headless-out` |

Over stdin/stdout, the client starts it as a subprocess (the Python client does; in GDB,
`target remote | yagbae-headless game.gba`). Stdout is then the protocol only; anything else goes
to stderr.

**Startup banner**, on stderr (which clients show): what was loaded (ROM, game code, BIOS,
start mode, backup type), then hints for whoever is driving:

```
yagbae-headless: suite.gba (code ----), BIOS built-in, skip-boot, backup none
  emulator commands: monitor help
  in gdb, after a monitor command that runs the machine: flushregs before reading registers
```

## RSP: the packets supported

The framing is RSP's: `$<data>#<checksum>`, acknowledged with `+` until no-ack mode. The
smallest set a debugger needs to attach, plus watchpoints:

| Packet | Does | Over |
|---|---|---|
| `qSupported` | announces `PacketSize`, `qXfer:features:read+`, `swbreak+` | |
| `qXfer:features:read:target.xml` | the stub serves GDB's standard ARM core description (`org.gnu.gdb.arm.core`: r0–r12, sp, lr, pc, cpsr, fps) — a fixed string, no external file | |
| `?` | why it last stopped (a stop reply) | |
| `g` / `G`, `p` / `P` | read / write all registers, or one | `cpu_state`; writing needs a core setter |
| `m` / `M` | read / write memory, hex | `peek*` for reads; writes on the bus path (below) |
| `c` | continue until a stop point, or an interrupt (`0x03` on the input) | `run` |
| `s` | one CPU instruction (DMA units and idle time before it run too) | `run(1)` until the CPU has executed one |
| `Z0`/`z0`, `Z1`/`z1` | set / clear a breakpoint (software and hardware alike) | `add_breakpoint` |
| `Z2`/`Z3`/`Z4` and `z…` | write / read / access watchpoints | `add_watchpoint` |
| `qRcmd,<hex>` | a monitor command (below) | |
| `QStartNoAckMode` | stop sending and expecting `+` acknowledgements  | |
| `qAttached`, `qC`, `qfThreadInfo`/`qsThreadInfo`, `H…` | one process, one thread | fixed replies |
| `D`, `k` | detach / kill: ends the session | |
| anything else | the empty reply: "not supported" | |

**The size bound.** `qSupported` announces `PacketSize=0x1000` and it is enforced: an `m`/`M`
longer than that is refused with `E01`, and a frame whose data runs past it — a client ignoring
the announcement — is dropped with `E01` too, so a request can't make the stub allocate an
unbounded reply.

**Stop replies**: `T05` (SIGTRAP), with `swbreak:;` for a breakpoint, and `watch:<addr>;`,
`rwatch:` or `awatch:` for a watchpoint, as GDB expects. `T02` (SIGINT) after an interrupt.

**Reads are pure; writes are not.** `m` reads through `peek` (`debugging.md`), so a debugger's
own reads never enter the bus — which means `Z2`/`Z3`/`Z4` and the `read`/`write` conditions
fire only on **program** (CPU or DMA) accesses. `M`/`P` go the other way and write through the
bus's normal write path, so a GDB `set` of an IO register (DISPCNT, DISPSTAT) takes effect. A
pure storage patch is the core's `poke`, and would arrive as its own monitor command if one is
ever needed.

**The PC** in registers and stop replies is the address of the **next instruction to run**,
not the pipelined `r15` (+8 in ARM, +4 in Thumb), as GDB expects.

**Thumb**: GDB says the breakpoint's size (`Z0,<addr>,2` or `,4`); the core's breakpoints are
by address, so the size is accepted and ignored. GDB learns the state from `cpsr`'s T bit.

**`fps`** is the standard core feature's floating-point status pseudo-register. The ARM7TDMI
has no FPU, so it is reported as a constant `0` (register 17, the last of the 18-word `g`
block), matching `org.gnu.gdb.arm.core` exactly.

## Monitor commands

`qRcmd` packets: `monitor(…)` in the Python client, `monitor <command>` in GDB or LLDB. Each
replies with text lines (`O` packets), then `OK`; a refusal is one of those lines (state
unchanged), not an `E01`, because GDB's `rcmd` accepts only `OK` as the terminator and drops the
connection on an `E`. Numbers are decimal or `0x` hex; addresses and values print as
`0x` hex, and every address an argument takes is plain numeric — no register or IO-register
aliases.

In GDB, after a monitor command that runs the machine, its cached registers are stale:
`flushregs` (or any `stepi`) refreshes them. The Python client doesn't cache: `registers()`
always asks.

### Help

The monitor commands are ours, so nobody arrives knowing them: they describe themselves, the
way other stubs do (OpenOCD, J-Link).

| Command | Lines |
|---|---|
| `help` | every command, one per line: its syntax, then a one-line description |
| `help <command>` | that command in full: syntax, arguments with their defaults, what it prints, an example |

The help text lives next to each command's parser, so a command can't exist without it. A test
checks every command has an entry and every entry parses.

### Running

Running commands — `frame`, `until`, `press`, and only these — end their text output with a
**stop line**: the last line before the `OK`, saying why they stopped and where. It is the
`qRcmd` counterpart to the `T05` stop reply that `c`/`s`/`?` use:

```
stop <reason> frame=<n> cycle=<n> pc=0x<pc>
```

Reasons: `done`; `break 0x<addr>`; `watch <r|w> <size> 0x<addr> = 0x<value> by cpu
pc=0x<pc>` or `by dma<n>`; `until` (the condition held); `limit` (hit `max`); `interrupt` (the
client sent `0x03`); `stopped` (the CPU is in Stop mode; only `keys` can wake it).

**Interrupting.** Every running command can be interrupted: `0x03` on the input stops it at the
next frame or step, ending `c` with `T02` (above) and a monitor command with a stop line of
reason `interrupt`. The input is therefore read on its own thread for the whole session, not
just around `c`.

| Command | Does |
|---|---|
| `frame [n]` | run `n` frames (1), to the start of VBlank each |
| `until <cond> [max <frames>]` | run until `cond` holds, at most `max` frames (600) |

**Conditions**, checked inside the stub so there is no round trip per check (GDB's own
conditional breakpoints stop and ask at every hit). Each form compiles to the core's own
mechanism where one exists — `pc` to a breakpoint, `read`/`write` to a watchpoint, `vcount`
and `irq` to hooks — and only falls back to stepping with `run(1)` otherwise. Whether that
fallback is fast enough is measured, not assumed. Fixed forms only:

| Form | Holds when |
|---|---|
| `pc <addr>` | the next instruction is at `addr` |
| `read <addr> [count <n>]` | the `n`th read touching `addr` (1) has happened |
| `write <addr> [count <n>]` | the `n`th write touching `addr` |
| `mem8\|mem16\|mem32 <addr> ==\|!= <value>` | memory compares so (read with `peek`) |
| `vcount <line>` | the PPU is on scanline `line` |
| `irq` | the CPU has taken an interrupt |

The exact tokens — the `mem8|mem16|mem32` and `==|!=` alternatives, the `count` and `max`
keywords — are fixed in `help until`, and a test parses every form.

### Input

| Command | Does |
|---|---|
| `keys [<button>…]` | hold exactly these from now on; none releases all. Buttons: `A B L R Start Select Up Down Left Right` (the primitive) |
| `press <button>[+<button>…] [n]` | sugar for `keys <b>`, `frame n` (2), `keys`, `frame 2`; ends with a stop line |

`press` is sugar for exactly that sequence — `keys` is the only input primitive, and anything
`press` does can be written out. Why it runs two frames after releasing rather than one or
three (the settle margin) belongs in `help press`.

### Looking (what RSP doesn't cover)

| Command | Lines |
|---|---|
| `cpu` | everything RSP's ARM register layout leaves out: the banked registers, every mode's `spsr`, the pipeline |
| `disasm <addr> [n] [arm\|thumb]` | `0x<addr>: <opcode> <text>`, from the core's disassembler; the CPU's current state if not given |
| `device <name>` | the device's snapshot, one field per line as `path: value` (`timers[0].reload: 0xFFFF`). Names: `ppu apu irq timers dma keypad sched waits backup` |
| `text <bg> [offset <n>]` | a background drawn with an ASCII font, decoded to the visible 30×20 characters (`help text` has the rules) |
| `shot <name>` | writes the frame as PNG to `<dir>/<name>.png`; the line is the path |

Each snapshot **prints itself**: `Display` for `CpuState`, `PpuState`, `InterruptState`,
`TimerState`, `DmaState`, `KeypadState`, `SchedulerState`, `WaitState`, `BackupState`,
`ApuState` in the core (`state.rs`), one field per line as `path: value` (`timers[0].reload:
0xFFFF`), raw register values next to the decoded fields. `cpu` and `device` are that text —
`device` names which snapshot (the four `timers` numbered, `TimerState` printing one timer);
`disasm` is the core's `Gba::disasm`. So the runner adds only which snapshot a name means,
and the same text is available to any other caller (a failure dump, and the frontend if it
serves RSP).

`text` exists to get the on-screen text cheaply, as text — no screenshot to post-process and no
tile map to decode yourself. It is a font decoder, not a tile-map viewer: it assumes the ROM
draws characters consecutively into a text-mode background, so `character = 32 + tile index -
offset`, where `offset` is the tile that shows ASCII space (`offset` defaults to 32; `help text`
has the exact rules). It follows `SCX`/`SCY`, so it
matches `shot`. A non-text-mode background is refused (`E01`); `shot` covers that.
`disasm` is the same text the timeline prints; GDB users also have GDB's own (`x/i`).

### Timeline

| Command | Does |
|---|---|
| `timeline on [<kind>=<n>…]` | start recording; ring sizes per kind (`events io steps dma input backup`), the core's per-kind defaults unless overridden (`help timeline` has them) |
| `timeline off` | stop and discard |
| `timeline [n] [<kind>…]` | the last `n` entries (32), oldest first, optionally only these kinds; one per line (`Display`) |

### Machine state

| Command | Does |
|---|---|
| `state save <slot>` / `state load <slot>` | a snapshot of the whole machine, in memory (`Gba::machine` / `restore`, ROM-free); slots are names |
| `save <name>` | writes the backup's contents to `<dir>/<name>.sav` |

`state` is in memory; whole-state files aren't a `state` subcommand, though the core writes
them now (`savestate.md`). A `state load` appends a `state load` marker to the timeline rather
than clearing it, and a refusal (wrong ROM or BIOS, a corrupt file) leaves the target as it was.

### Sound

| Command | Does |
|---|---|
| `wav <name> [frames] [solo <source>]` | enables sound, runs `frames` frames (60, at most 3600), and writes `<dir>/<name>.wav` as stereo 16-bit PCM at 48 kHz; `solo ch1..ch4` or `a`/`b` renders one source (a *stem*). Prints the path, then a health line (`<n> frames, <n> dropped`) |

`wav` is the audio analogue of `shot`: a bounded, deterministic capture to inspect offline (a
spectrum, a waveform, a diff against a reference). `solo` isolates a channel when the mix is
wrong but the source isn't obvious; the `dropped` count is the transport's crackle canary (zero
in a normal capture, which drains every frame). The `device apu` snapshot (`apu.md`) shows the
registers and channels in text.

### Replay

| Command | Does |
|---|---|
| `replay <name>` | loads `<dir>/<name>.state`, checks it against the replay's `state crc32=`, and runs `<dir>/<name>.replay` (the input log) to the recording's `end`; a stop line says where it stopped |

A replay is a pair the frontend writes (`debugger.md`): the input log and the start state it
begins from. `replay` is a running command: breakpoints, watchpoints and `0x03` still stop it.

## The Python client

`tools/yagbae_rsp.py`: about 150 lines, standard library only (`subprocess`, `struct`), run with
`python3 -I`. The count is a target, not a constraint: correct `qSupported` handling, `$`/`#`/`}`
escaping and no-ack sequencing come first if they cost lines. It starts the stub, switches to
no-ack mode, and offers plain functions:

| Function | Packet |
|---|---|
| `Gba(rom, *options)` | starts `yagbae-headless` with those options |
| `registers()` | `g`, as a dict: `r0`–`r15`, `cpsr` (the trailing `fps`, always 0, is dropped) |
| `read(addr, length)` | `m`, as bytes |
| `break_at(addr)`, `watch_write(addr, len)`, `watch_read`, `watch_access` | `Z0`, `Z2`–`Z4` |
| `cont()`, `step()` | `c`, `s`; the stop reply |
| `monitor(command)` | `qRcmd`; the output as text (a refusal is text too) |
| `close()` | `k` |

Run as a program (`python3 -I tools/yagbae_rsp.py game.gba`), it's interactive: each line is a
monitor command; a line starting with `!` is a raw packet.

It's also **the stub's integration test**: a test drives the built binary through it (`help`,
`frame`, a read, a watchpoint), which keeps the two in step and checks the protocol the way a
real client sees it. The test finds the binary through Cargo's `CARGO_BIN_EXE_yagbae-headless`
rather than assuming a path.

## Example

With the Python client, the H-blank investigation (`ppu.md`): run to the test, keep a state,
trace, and go back to try again:

```python
gba = Gba("suite.gba")
gba.monitor("frame 300")
for _ in range(12):
    gba.monitor("press Down")
gba.monitor("press A 1")
gba.watch_write(0x04000004)          # DISPSTAT: the test starts
gba.cont()
gba.monitor("state save before")
gba.monitor("timeline on")
gba.cont()                           # the test ends
print(gba.monitor("timeline 200 events io"))
gba.monitor("state load before")     # again, looking at something else
```

The same through GDB (`gdb-multiarch`; the system `gdb` is x86 only):

```
(gdb) set architecture armv4t
(gdb) target remote | yagbae-headless suite.gba
(gdb) monitor frame 300
stop done frame=300 cycle=84268800 pc=0x0800051c
(gdb) monitor text 1 offset 32
  Game Boy Advance Test Suite
Select suite
…
(gdb) watch *(short *)0x04000208
(gdb) continue
Hardware watchpoint 1: *(short *)0x04000208
Old value = 1
New value = 0
(gdb) x/2wx 0x03000000
0x3000000:  0xe3a00000  0x00000001
```

## Relation to the rest

- **Input logs** (`debugger.md`): a stream of `keys` and `frame` commands is an input log, paired
  with the state it was recorded from (`<name>.state`). A `replay` command that loads the state
  and reads the log comes with the format.
- **The core**: every packet and command wraps something `Gba` already has, except three:
  setting registers (`G`/`P`), the disassembler for `disasm` (`pub(crate)` now), and the
  condition hook for `until` (above).
- **The crate**: `yagbae-headless`, a binary over `yagbae-core` (no frontend or other workspace
  crates); `shot` uses the `png` crate for encoding.

## Open

- Whether `until`'s default limit of 600 frames (10 seconds) is right.
