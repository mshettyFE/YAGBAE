# Cartridge

Everything on the Game Pak besides the ROM itself: the **backup** chip a game saves to (SRAM,
Flash or EEPROM), and the **GPIO port** some carts have (for a real-time clock, and for solar
sensors, rumble and tilt, all out of scope here). Done before the PPU because it's the remaining
piece most likely to change the public API: the host has to hand a save in and get it back.
(The bus doesn't change: reads stay pure except EEPROM's, which needs one hook, below.)

Hardware facts from GBATEK ("GBA Cart Backup IDs", "... SRAM/FRAM", "... EEPROM",
"... Flash ROM", "GBA Cart I/O Port (GPIO)", "GBA Cart Real-Time Clock", read from the
mGBA-hosted mirror, `mgba-emu.github.io/gbatek`). Not found in what was read, so *verify*:
reads past a small ROM's end (the emulator's offset / 2 pattern, `bus.md`), and the RTC's serial
command format (GBATEK points to its NDS RTC section).

**Naming**: the chip is the **backup** (GBATEK's word), not the "save", in code. "Save state"
will mean a snapshot of the whole machine (rewind, `Clone` on `Gba`), and the two shouldn't
share a word. The host-facing file is still a "save file".

## Hardware

### Which chip: the ID string

The header has no backup-type field. Nintendo's save library leaves an ID string in the ROM,
"located at a word-aligned memory location, the string length should be a multiple of 4 bytes
(padded with zero's)":

| ID | Chip | Size |
|---|---|---|
| `EEPROM_Vnnn` | EEPROM | 512 bytes or 8 KB (the ID doesn't say which) |
| `SRAM_Vnnn` | SRAM / FRAM | 32 KB |
| `SRAM_F_Vnnn` | SRAM / FRAM | 32 KB |
| `FLASH_Vnnn` | Flash (older library) | 64 KB |
| `FLASH512_Vnnn` | Flash | 64 KB |
| `FLASH1M_Vnnn` | Flash | 128 KB |

GBATEK's version of this table omits `SRAM_F_Vnnn`, a separate library variant (Fire Emblem
and others) that is still the 32 KB SRAM chip; it was found from a game's ID string, not the
document. `nnn` is the library version. Games without the library (homebrew, a few commercial
ones) have no ID, or the wrong one: detection needs a host override.

### SRAM / FRAM

- 32 KB at `0x0E00_0000`; the memory map allows up to 64 KB (`0x0E00_0000–0x0E00_FFFF`), and
  the emulator's `Save` mapping already mirrors every 64 KB. Mirroring of a 32 KB chip within
  that: not in GBATEK, *verify*.
- **8-bit bus**: "should be accessed by LDRB, LDRSB, and STRB opcodes only". What wider accesses
  do isn't stated; the emulator already repeats the byte on reads and writes one lane
  (`bus.md`), *verify*. DMA can't reach it ("All memory (except GamePak SRAM) can be accessed by
  16bit and 32bit DMA").
- Wait states from `WAITCNT` bits 0–1 (already done, `waitcnt.md`). No commands, no delays:
  plain memory.

### Flash (64 KB, 128 KB)

In the same `0x0E00_0000` area, also 8-bit. Plain reads return the data, but writes are
**commands**, each starting with the unlock sequence `[0x5555] = AA, [0x2AAA] = 55` (offsets in
the area), then:

| Command | Then | Done when |
|---|---|---|
| `[0x5555] = 90` | ID mode: `[0]` reads the manufacturer, `[1]` the device | `AA 55`, `[0x5555] = F0` leaves it |
| `[0x5555] = 80`, `AA 55`, `[0x5555] = 10` | erase the whole chip | `[0]` reads `FF` |
| `[0x5555] = 80`, `AA 55`, `[n000] = 30` | erase 4 KB sector n | `[n000]` reads `FF` |
| `[0x5555] = A0`, `[addr] = data` | write one byte (to an erased byte) | `[addr]` reads `data` |
| `[0x5555] = B0`, `[0] = bank` | 128 KB only: which 64 KB bank the area shows | at once |

- Erased bytes read `FF`. A write can only clear bits, which is why sectors are erased first
  (*verify* that a write to an unerased byte ANDs).
- **Chip IDs** (device:manufacturer): SST `D4BF`, Macronix `1CC2`, Panasonic `1B32`, Atmel `3D1F`
  (64 KB); Sanyo `1362`, Macronix `09C2` (128 KB). Games read the ID to choose their timeouts,
  and some only work with particular chips (*verify* which), so the chip is a choice, not just
  a size.
- **Atmel** is different: no sector erase, and writes go in 128-byte pages. Leave it out
  (games accept other chips' IDs).
- **Timing**: GBATEK gives only timeouts (SST: 10 ms write, 40 ms sector, 200 ms chip), "average
  timings are unknown". Games poll for completion, so finishing at once works.

### EEPROM (512 bytes, 8 KB)

A serial chip, one data bit wide (bit 0 of the data bus), in the ROM area:

- **Where**: the top of the third ROM window, `0x0D00_0000–0x0DFF_FFFF`, on carts of 16 MB or
  less. With a 32 MB ROM, only `0x0DFF_FF00–0x0DFF_FFFF` (and the ROM ends 256 bytes short).
- **Accessed by DMA 3**, halfword units, one bit per halfword (bit 0), both addresses
  incrementing. Except polling for ready, which is an ordinary `ldrh`.
- **Address width**: 6 bits (512 bytes, as 64 8-byte blocks) or 14 bits (8 KB; only the low 10
  used). The chip doesn't say which; the game does, by its transfer lengths.
- **Read**: send `1 1`, the address (MSB first), `0` (9 or 17 bits); then read 68 bits: 4 to
  ignore, then the 64 data bits, MSB first.
- **Write**: send `1 0`, the address, 64 data bits, `0` (73 or 81 bits). Then busy for "ca.
  108368 clock cycles (ca. 6.5ms)": reads return bit 0 = 0 until ready, then 1.
- What reads return otherwise (idle, or mid-command): not stated, *verify* (emulators return
  1).

### GPIO (and the RTC behind it)

Three halfword registers inside the ROM, at `0x0800_00C4` (data, bits 0–3), `0x0800_00C6`
(direction per pin, 1 = out), `0x0800_00C8` (bit 0: 1 = readable). "In write-only mode, reads
return 00h (or possible other data, if the rom contains non-zero data at that location)", so
until a game enables reading, those addresses read the ROM as usual (*verify*). "STRB opcodes are
ignored".

The port is "contained in the ROM-chip": the same addresses on every cart that has one,
whatever the ROM's size. Which device is behind it varies (RTC; Boktai's solar sensor;
WarioWare Twisted's gyro and rumble). Not stated: whether the other ROM windows' mirrors show
it (assumed yes, *verify*), what output pins read (assumed: as written), and "STRB opcodes are
ignored" carries GBATEK's own "only in DS mode?".

The **RTC** (Seiko S3511; GBATEK lists Boktai, the P-Letter series, Rockman EXE 4.5; the
Pokémon RSE family by common knowledge, not in GBATEK) sits on three pins: SCK (bit 0), SIO
(bit 1), CS (bit 2). From GBATEK's GBA section and the DS section it defers to ("almost the
same"):

- **Transfer**: CS high starts it (SCK high first), CS low ends it. A command byte, then data
  bytes, **all LSB first** (Seiko's document writes commands MSB first: the same wire order,
  written the other way round). The game sets SIO with SCK low, the chip takes it on the rising
  edge; reading, the chip puts out a bit at each falling edge, sampled with SCK high.
- **Command byte**: `0110` in bits 0–3, the register in 4–6, read (1) in 7.
- **Registers** (number, bytes): force reset (0, none: all to `00h`, day and month `01h`),
  date and time (2, 7: year, month, day, weekday, hour, minute, second), force IRQ (3, none),
  control (4, 1), time (6, 3). The alarms (1, 5) and free (7) "always FFh". Reset and IRQ are
  "strobed by ANY access", reads too.
- **Control**: bit 3 per-minute IRQ, bit 6 24-hour mode ("usually 1"), bit 7 power lost
  (read-only, cleared on read), bits 1 and 5 unknown (read/write). `82h` after a battery
  failure, `00h` after a reset; no value given for a good battery.
- **Values**: BCD; years 2000–2099; weekday 0–6, "custom assignment, usually 0=Monday?"; the
  hour's PM flag is **bit 7** on the GBA (bit 6 on the DS), read-only in 24-hour mode (set from
  12:00); in 12-hour mode 12 o'clock is `00h`.
- **Interrupts**: through an inverter to the cartridge's IRQ pin ("wrong" edge). Not modelled.
- **Detection**: none (game codes starting `U` are Boktai): the host opts in.
- **In the emulator**: the control's **power-lost bit is never set**, so a game always sees a
  healthy clock and never shows the "internal battery has run dry" message; the user sets the
  time instead (`frontend.md`, step 2), and the clock is **frozen between sessions** — it advances
  in emulated cycles only while playing, never re-synced to host time. That determinism is what
  save states and input logs (`savestate.md`) rely on, and jumping the date forward is a feature, not
  a bug: an emulator is meant to give more control than the device.

### Which chips have state

"State" here means more than the stored bytes: something the chip is in the middle of, which
decides what the next access does.

| Chip | State beyond the bytes | Needs time? | Reads change it? |
|---|---|---|---|
| **SRAM / FRAM** | none: plain memory | no | no |
| **Flash** | where it is in a command (unlock step, waiting for the byte to write or the sector to erase), ID mode, the bank (128 KB) | no: completes at once | no: ID mode only changes what a read shows |
| **EEPROM** | the input shift register (a command being built), the output queue (bits being read out), the width once inferred, busy until `ready_at` | yes: the busy period after a write | **yes**: each read shifts out the next bit |
| **GPIO + RTC** | the pins and their directions, readable or not, the RTC's place in a serial transfer, its control register, the time | yes: the clock counts emulated cycles | no: bits shift on the game's *writes* to the clock pin; a read only samples the data pin |

Out of scope (`Not yet`), but stateful the same way: the solar sensor (a counter clocked by GPIO
writes, compared with a light level from the host), the tilt sensor (a write starts a sample,
reads return latched values from the host), rumble (a pin the host reads).

So **EEPROM is the only chip whose reads have side effects**, and **only EEPROM and the RTC need
`now`**, both by comparing against it when accessed, never by events. That's what keeps the
design below small.

**Not machine state: the completed command.** Both Flash and EEPROM keep the last command they
finished in a `command: Option<BackupCommand>` field — `Flash::write` sets it, `Eeprom::run` sets
it — purely as a hand-off to the timeline recorder: `take_command` consumes it in the same bus
access that produced it, so it is `None` between accesses and never reaches a save state
(`#[serde(skip)]`; `savestate.md`). It is tracing output, not something the next access reads;
restoring it would be wrong (a stale command would re-report an event the timeline already has),
and it stays outside `MachineState` exactly as the timeline, profile and watchpoints do.

## The device: `Cartridge`

`hardware/cartridge.rs` gathers what's on the cart, now scattered over `Hardware` (`rom`,
`save`) and the ROM handler:

```rust
pub(crate) struct Cartridge {
    rom: Box<[u8]>,
    backup: Backup,
    gpio: Option<Gpio>,          // carts that have one (detected, or told)
}

enum Backup {
    None,
    Sram(Box<[u8; 32 * KB]>),
    Flash(Flash),                // the command state machine, the bytes, the chip ID, the bank
    Eeprom(Eeprom),              // the bit queues, the bytes, the width once known, ready_at
}
```

- **Reads stay pure; the read interface doesn't change.** SRAM is plain memory. Flash's ID
  mode and bank are state set by writes, which a read only looks at. The RTC's bits shift on
  the game's writes to the clock pin, and a GPIO read only samples the data pin. **EEPROM is
  the one exception**: each read strobe makes the chip shift out its next bit (the address
  doesn't select it), so two reads of the same address return different bits. That needs one
  hook, not a new interface: the pure `load` (shared with `peek`) returns the bit at the head
  of the output queue, and `read_mapped`, already `&mut`, then calls
  `Cartridge::after_read` to pop it (sketch: "The EEPROM hook", below), the way it calls `trace_io` after an IO `load`. The
  `Bus` trait, `Hardware::read` and `peek` are unchanged.
- **Every state change happens at the access that causes it** (writes, and EEPROM's pop), as
  for the other devices; no loop-level update pass. Nothing needs time to pass on its own:
  EEPROM's busy period and the RTC's clock are worked out from `now` when accessed. (The
  alternatives, and why not: "Approaches considered and not taken", below.)
- **Writes** reach `Cartridge::write` from the `Save` and ROM handlers. ROM writes now go nowhere;
  with EEPROM or GPIO they reach the chip.
- **EEPROM as two queues**: bits written go into an input queue. The command they make runs
  at the **first read after them**: every command is followed by one (the data after a read
  request, polling for ready after a write), and by then its length is known: 9 / 17 bits a
  read request, 73 / 81 a write. A read fills an output queue (4 bits to ignore + 64), a
  write stores 8 bytes and sets `ready_at` from the time of its last bit. Reads pop the output
  queue, or report ready / busy. `load` stays pure: it shows what running the waiting command
  would (the first bit to ignore, or busy).
- **EEPROM's width** is fixed by the first command's length (9 / 73: 6 bits, 17 / 81: 14),
  unless the host said. Running commands at the read is what makes this work without DMA 3's
  count, so it doesn't couple the chip to DMA, and a game sending bits with the CPU works too.
  Until the width is known, `save()` is `None` (nothing can have been written yet). Any other
  length, wrong start bits, or the other width later: ignored, `strict_violation!`.
- **Time**: EEPROM's busy period needs `now` (`ready_at = now + 108_368`, compared on read). No
  events: nothing happens when it ends, a read just sees it. Flash completes at once.
- **Misuse** (a broken unlock sequence, a 16-bit access to SRAM, an EEPROM read with nothing
  queued) is a `strict_violation!` candidate, not an error.

### The EEPROM hook

A sketch. `read_mapped` gains one arm, next to the IO trace:

```rust
fn read_mapped<T: Width>(&mut self, m: &Mapping, addr: u32, access: Access) -> Timed<T> {
    if m.target == Target::Io {
        self.run_due_events();
    }
    let value: T = self.load(m, addr);                 // pure: what peek also returns
    match m.target {
        Target::Io => self.trace_io(IoDirection::Read, m, addr, T::SIZE, value.to_u32()),
        // An EEPROM read strobe: the chip moves on to its next bit.
        Target::Rom { window } => self.cartridge.after_read(window, m.offset(addr)),
        _ => {}
    }
    let cycles = self.wait_states.cost(m, align(addr, T::SIZE), T::SIZE, access);
    self.charge(value, cycles)
}
```

`load`'s ROM arm asks the cartridge, passing `now` for ready / busy (still `&self`):

```rust
Target::Rom { window } => self.cartridge.load(window, m.offset(addr), self.scheduler.now),
```

and in `cartridge.rs`:

```rust
impl Cartridge {
    /// What a read at `offset` in `window` returns. Pure.
    pub fn load<T: Width>(&self, window: RomWindow, offset: u32, now: u64) -> T {
        match self.eeprom_at(window, offset) {
            Some(eeprom) => T::from_u32(eeprom.data_bit(now) as u32),   // bit 0; the rest read 0 (verify)
            None => self.rom_value(offset),                               // today's load_rom_value
        }
    }

    /// A read at `offset` happened (not a peek): EEPROM consumes the bit it showed.
    pub fn after_read(&mut self, window: RomWindow, offset: u32) {
        if let Some(eeprom) = self.eeprom_at_mut(window, offset) {
            eeprom.output.pop_front();
        }
    }

    /// The EEPROM, if this cart has one and `offset` in `window` reaches it: the third window
    /// from 16 MB up (0x0D00_0000), or only its last 256 bytes with a 32 MB ROM.
    fn eeprom_at(&self, window: RomWindow, offset: u32) -> Option<&Eeprom> { ... }
}

impl Eeprom {
    /// The data line: the next bit of a read's output, if one is being read out; otherwise
    /// ready (1) or busy after a write (0).
    fn data_bit(&self, now: u64) -> bool {
        match self.output.front() {
            Some(&bit) => bit,
            None => now >= self.ready_at,
        }
    }
}
```

Writes are the same shape in `store`: bit 0 of the halfword goes into the input queue, and a
complete command runs at once (a read fills `output` with 4 dummy bits and the 64 data bits; a
write stores the block and sets `ready_at = now + 108_368`).

What follows from it:

- **`peek` shows the next bit without taking it**: it calls only `load`. A debugger can look at
  the EEPROM area as often as it likes without disturbing a transfer.
- **A word read is two strobes**: the cartridge bus is 16 bits, so a 32-bit read is two halfword
  accesses. The hook pops once per halfword (`T::SIZE.bytes() / 2`, at least one), *verify*.
  Games use halfword DMA, so it rarely matters.
- **Instruction fetches strobe it too** (they go through `read_mapped`), which is right. But a
  future **prefetch buffer** must not read ahead into the EEPROM area, or it would take bits the
  game never asked for. A constraint for the prefetch design.

## The host side

The public API's changes. Proposed:

```rust
pub enum BackupType { None, Sram, Flash64K, Flash128K, Eeprom512, Eeprom8K, Eeprom }  // `Eeprom`: size inferred

pub struct Cartridge { /* public, a builder */ }
impl Cartridge {
    pub fn new(rom: Vec<u8>) -> Cartridge;                    // backup type detected, no save data
    pub fn with_backup_type(self, kind: BackupType) -> Cartridge;  // override detection (before with_save)
    pub fn with_save(self, data: &[u8]) -> Cartridge;           // a save file's contents
    pub fn backup_type(&self) -> BackupType;                    // as detected or given
    pub fn with_rtc(self, start: DateTime, settings: RtcSettings) -> Cartridge;  // a clock: the host's time, and what a game set
}
impl From<Vec<u8>> for Cartridge { ... }                         // so `Gba::new(rom)` still works

impl Gba {
    pub fn new(cart: impl Into<Cartridge>) -> Gba;              // likewise with_bios, boot
    pub fn save(&self) -> Option<&[u8]>;                        // the backup's contents, as a save file
    pub fn save_changed(&mut self) -> bool;                     // written since the last call
}
```

- **`impl Into<Cartridge>`** keeps every `Gba::new(rom)` call (tests, test ROMs) as it is: a ROM
  alone is a cartridge with a detected backup and no save. One constructor per start-up kind
  (`new`, `with_bios`, `boot`), not per option.
- **Save files**: SRAM 32 KB, Flash 64 / 128 KB, EEPROM 512 bytes / 8 KB, the bytes as the chip
  holds them. Files of another size (a 64 KB SRAM file from another emulator, say) are padded or
  cut, never rejected. **EEPROM's byte order** within its 8-byte blocks must match what other
  emulators write so save files move between them: *verify* (mGBA's files are the reference).
- **When to write the file** is the frontend's business: `save_changed` says when there's
  something new (polled once a frame, written after a quiet second, say). The core does no
  file IO.
- **Determinism**: the RTC never reads the host's clock. The host gives the date and time at
  power-on, and the RTC counts emulated cycles from there. The same inputs replay to the same
  times (input logs, rewind, tests), and a frontend that wants wall-clock time passes "now".

## What changes, and what doesn't

No cartridge chip forces a major API change, inside the core or out.

**Inside the core**: the bus is untouched (the `Bus` trait, `read`, `write`, `peek`). What does
change is small and local: `rom` and `save` move from `Hardware` into a `Cartridge` field;
`load`'s ROM arm passes the window and `now`; `read_mapped` gains EEPROM's one hook. Writes
reach the cartridge through the existing `&mut` write path. Nothing changes in the loop, the
scheduler or `Signals`.

**The public API: additions, nothing broken.** A save has to get in and out, or saving is
useless:

- save data in, and a backup-type override (`Cartridge::with_save`, `with_backup_type`);
- save data out, and when it changed (`Gba::save`, `save_changed`);
- the RTC's start time (`with_rtc`), required for determinism, not a convenience;
- debugging: `backup_state`, `TimelineKind::Backup`, as for the other devices.

With `Gba::new(cart: impl Into<Cartridge>)`, every existing `Gba::new(rom)` still compiles: a ROM
alone gets a detected backup and no save. The one exception is code matching `TimelineKind`
exhaustively, which a new kind breaks (as `Input` did): the normal cost of a timeline kind, not
a design change.

### Approaches considered and not taken

- **Buffering every chip and updating them all at the loop level**, so bus accesses only touch
  buffers. The bus needs no change anyway (above). And a batch pass is only equivalent if no step
  reads what an earlier access in the same step changed (an `ldm` from EEPROM would read one
  bit several times); the read path would still have to record that a read happened (mutation
  there anyway, just deferred); and it costs every step, where reacting at the access costs
  nothing when no game touches the chip. Deferring is what `Signals` does, for effects that
  cross between devices (borrowing two at once); cartridge effects stay inside one device.
- **Deriving EEPROM's bit from the address** (offset / 2, since games DMA from incrementing
  addresses), which would keep its reads pure. The real chip ignores those address bits, so a
  game using a fixed or different source address would break. The queue models the chip.

So the cartridge doesn't threaten the architecture; it adds about five public methods. Doing it
before the PPU is still worth it: those methods decide what a `Gba` is constructed from, cheaper
to settle now than once a frontend depends on it.

## Debugging

- **Snapshot**: `Gba::backup_state() -> BackupState`: the type and size; for Flash, the command
  state (idle, unlocked, ID mode, ...) and the bank; for EEPROM, the width, the bits queued in
  and out, busy / ready. `peek` already shows the contents (ROM area and `0x0E` area), except
  EEPROM's, which isn't on the bus: a `backup_peek(offset)`, or the contents in the snapshot.
- **Timeline** (done): `TimelineKind::Backup(BackupCommand)` for each completed command, and
  for writes that went nowhere (no chip; a Flash write no command expects; bits that aren't an
  EEPROM command). See `debugging.md`, "Backup entries".

## Tests

- Detection: each ID string at a word-aligned offset; a misaligned one is ignored; no ID gives
  `None`; the override wins.
- SRAM: byte read-back, the 64 KB mirroring, a save handed in reads back, `save()` returns it,
  `save_changed` after a write and not after a read.
- Flash: each command (with `FF` after erases, `AND` writes, ID mode reads, the bank switch on 128
  KB), a broken sequence does nothing, a save round-trips.
- EEPROM: a read and a write of one block through DMA 3, for both widths; width inferred from the
  first command; busy for 108368 cycles after a write (an `ldrh` loop sees 0 then 1), in both
  timing modes; `peek` consumes nothing; the 16 MB / 32 MB address ranges.
- GPIO: reads show the ROM until the readable bit; direction masks.
- RTC: commands, BCD, time advancing with cycles, the start time given; same inputs, same
  readings.
- Test ROMs: jsmolka's `save/` ROMs (MIT, `yagbae-core/tests/roms/save-*.gba`, run by
  `gba/rom_tests.rs`): no backup, SRAM, Flash 64 KB and 128 KB. They check reads with no chip
  (`FF`), new memory (`FF`), the mirrors (`+0x10000`, `+0x0100_0000`), wide loads (the byte
  repeated) and stores (the addressed lane), chip and sector erase, and the bank switch. All
  pass. Still uncovered: EEPROM, the RTC, and a real game's backup library.

## Order of work

Each a stop for review.

1. **`Cartridge`** (done): ROM and SRAM moved into `hardware/cartridge.rs`, no behaviour change.
   For now it has methods per area (`load_rom`, `poke_rom`, `load_backup`, `store_backup`) and a
   plain `sram` field: the `Backup` enum comes with step 2, and the `window` / `now` arguments
   with EEPROM (step 4).
2. **The host side, with SRAM** (done): the public `Cartridge` builder, `BackupType`, detection,
   `with_save`, `save`, `save_changed`. SRAM sized 32 KB, seen twice in the 64 KB area. Choices
   to *verify*: with no backup the area ignores writes. Settled by jsmolka's save ROMs (see
   Tests): new SRAM (and a short save's padding) reads `FF` (first chosen as zeros, which
   `save-sram.gba` failed), the area reads `FF` with no backup, and the wide accesses. A chip not emulated yet (Flash, until step 3) is detected but acts
   as no backup (`save()` is `None`, so a host doesn't overwrite its save file). `with_backup_type`
   empties the backup, so it goes before `with_save`. The frontend doesn't load or write save
   files yet.
3. **Flash** (done, after EEPROM): the command state machine, chip IDs, 128 KB banks, in
   `hardware/cartridge/flash.rs`. Commands complete at once. GBATEK lists the IDs but not which
   games expect, so the chips are a choice to *verify*: Panasonic `1B32` for 64 KB, Sanyo
   `1362` for 128 KB (not selectable yet: `BackupType` gives only the size). Also to *verify*:
   a write ANDs into an unerased byte; ID mode shows the data at addresses other than 0 and 1;
   a chip erase clears both banks; a lone `[5555] = F0` (Macronix's "terminate after timeout")
   is accepted from any chip. A write no command expects drops the command
   (`strict_violation!`).
4. **EEPROM** (done): the mapping in the ROM's third window, the bit queues and commands, width
   inference, busy timing; the pop-after-read hook in `read_mapped`. Done before Flash, as the
   harder of the two. Choices to *verify*: the 4 bits to ignore read 0; a new chip (and a
   short save's padding) is `FF`; reads of any width show the bit in bit 0, the rest 0, and
   take one bit; a write drops what's left of an unfinished read; the stop bit isn't checked;
   the save file is the blocks in order, each byte's bit 7 sent first (mGBA's layout, by
   memory: check against one of its files).
5. **`BackupState`** (done): `Gba::backup_state()`, in `state.rs`: the type, the save file's
   size, `save_changed` (without clearing it), and per chip `FlashState` (the command step,
   ID mode, the bank, the chip ID) or `EepromState` (the width, the bits in and still out,
   `ready_at`, busy). **`TimelineKind::Backup`** (done, later): see "Debugging", above. The chips note the command
   their last access completed; `Cartridge` returns it, and `Hardware` records it from bus
   accesses (not pokes). The ROM tests' failure dump shows the last 32.
6. **GPIO and the RTC** (done): `hardware/cartridge/gpio.rs` (the port), `rtc.rs` (the chip and
   its calendar). Opt-in: `Cartridge::with_rtc(start, settings)`. The clock counts emulated
   cycles (2^24 a second) from the host's `DateTime`; what a game sets is an offset from that,
   with the weekday as a free counter and the control register, kept in `RtcSettings`, which
   `Gba::rtc_settings()` returns for the host to store with the save file (`save_changed`
   covers it). Choices to *verify*: the port in every ROM window; output pins read as written,
   undriven input pins 0; SIO 0 outside a read; control `40h` at power-on (24-hour), the
   power-lost flag never set; weekdays from Sunday (0); the year wrapping 2099 to 2000 (and the
   weekday with it); a time written takes effect from that second, the sub-second count
   carrying on. Ignored, `strict_violation!`: byte writes to the port, a command without the
   prefix, an invalid date or time. Not modelled: interrupts, the alarms.

## Not yet

- Other GPIO devices: solar sensor (Boktai), rumble, gyro, tilt sensor (its own registers in the
  `0x0E` area).
- Atmel Flash, DACS (debugger hardware only, "NOT used in normal game cartridges").
- Realistic Flash timing.
- Game-specific overrides (a database of known titles' types): the frontend's concern, through
  `with_backup_type`.
- Removing the cartridge while running (GBATEK's Game Pak IRQ).
