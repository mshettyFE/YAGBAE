# PPU

The picture: backgrounds, sprites (objects), windows and colour effects, drawn line by line
into a 240×160 frame. Built up piecemeal. This first part is **the registers**, in two
passes:

1. **Mechanics** (now): where each register is stored, which bits a write changes, what a read
   returns. No meaning attached; nothing drawn.
2. **Interpreting** (later): what the fields mean, and the side effects (the affine reference
   points' internal copies being reloaded and advanced). The field tables below are kept for
   that pass.

Rendering, timing, video memory, the host side and the order of work come in later sections.

Hardware facts from GBATEK ("LCD I/O Display Control", "... Interrupts and Status", "... BG
Control", "... BG Scrolling", "... BG Rotation/Scaling", "... Window Feature", "... Mosaic
Function", "... Color Special Effects", "GBA I/O Map", and the open-bus rule from "GBA
Unpredictable Things"), read from the mGBA-hosted mirror, `mgba-emu.github.io/gbatek`.

## What exists now

`hardware/ppu.rs` is the line timing: the blanking flags, `VCOUNT`, the VBlank / HBlank /
VCount interrupts, the HBlank and VBlank DMA triggers. `hardware/ppu/registers.rs`
(`LcdRegisters`) stores every LCD register as written, `DISPSTAT`'s enables and LYC included:
the mechanics below, **done**. `ppu.rs` adds only what comes from the timing, on reads:
`DISPSTAT`'s flags and `VCOUNT`. The PPU owns the whole range `0x000..=0x056`, so nothing there
is unused. The PPU also holds **palette RAM, VRAM and OAM** (`ppu/video_memory.rs`,
"Video memory lives in the PPU", below).

**It draws the whole picture**, by two drivers that must agree (per pixel, the reference;
catch-up, the real one): every background mode (text, affine tiled, bitmap), sprites
(regular and affine, a line ahead, within the cycle budget), windows, mosaic, colour
effects, forced blank and green swap, composited by priority into the frame `Gba::frame()`
hands out. Each part has its own section below; the fine details still to confirm are
marked *verify* throughout.

## The registers

`0x000`–`0x056` in the IO block. All halfwords, except the four affine reference points, which
are 32-bit values written as two halfwords.

| Offset | Name | Access | What |
|---|---|---|---|
| `0x000` | `DISPCNT` | R/W | mode, frame select, OBJ mapping, forced blank, layer and window enables |
| `0x002` | green swap | R/W | undocumented: bit 0 swaps green between pixel pairs |
| `0x004` | `DISPSTAT` | R/W, flags R | blanking and match flags, their IRQ enables, the line to match (done) |
| `0x006` | `VCOUNT` | R | the current line (done) |
| `0x008`–`0x00E` | `BG0CNT`–`BG3CNT` | R/W | per background: priority, tile and map bases, mosaic, colours, size |
| `0x010`–`0x01E` | `BG0HOFS`–`BG3VOFS` | W | scroll, text backgrounds |
| `0x020`–`0x026` | `BG2PA`–`BG2PD` | W | BG2's affine matrix |
| `0x028`, `0x02C` | `BG2X`, `BG2Y` | W (32-bit) | BG2's reference point |
| `0x030`–`0x036` | `BG3PA`–`BG3PD` | W | BG3's affine matrix |
| `0x038`, `0x03C` | `BG3X`, `BG3Y` | W (32-bit) | BG3's reference point |
| `0x040`, `0x042` | `WIN0H`, `WIN1H` | W | windows' left and right edges |
| `0x044`, `0x046` | `WIN0V`, `WIN1V` | W | windows' top and bottom edges |
| `0x048` | `WININ` | R/W | what shows inside windows 0 and 1 |
| `0x04A` | `WINOUT` | R/W | what shows outside all windows, and inside the OBJ window |
| `0x04C` | `MOSAIC` | W | mosaic sizes |
| `0x04E` | | | not used |
| `0x050` | `BLDCNT` | R/W | colour effect, and its first and second targets |
| `0x052` | `BLDALPHA` | R/W | alpha blending coefficients |
| `0x054` | `BLDY` | W | brightness coefficient |
| `0x056` | | | not used |

## Reads and writes: the mechanics

One rule covers almost every register: **a stored value, a mask of the bits a write changes, and
whether a read returns it.** Everything else is three exceptions.

| Offset | Register | Stored | Writable bits | A read returns |
|---|---|---|---|---|
| `0x000` | `DISPCNT` | 16 bits | `0xFFF7`; bit 3 too when the write comes from BIOS code | the stored value |
| `0x002` | green swap | bit 0 | `0x0001` | the stored value |
| `0x004` | `DISPSTAT` | 16 bits | `0xFF38` (IRQ enables 3–5, LYC 8–15) | the stored bits, with the flags (0–2) from the timing |
| `0x006` | `VCOUNT` | nothing | none | the current line, from the timing |
| `0x008`, `0x00A` | `BG0CNT`, `BG1CNT` | 16 bits | `0xDFFF` (no bit 13) | the stored value |
| `0x00C`, `0x00E` | `BG2CNT`, `BG3CNT` | 16 bits | `0xFFFF` | the stored value |
| `0x010`–`0x01E` | `BGnHOFS`, `BGnVOFS` | 9 bits | `0x01FF` | 0 (write-only) |
| `0x020`–`0x026`, `0x030`–`0x036` | `BGnPA`–`BGnPD` | 16 bits | `0xFFFF` | 0 (write-only) |
| `0x028`, `0x02C`, `0x038`, `0x03C` | `BGnX_L`, `BGnY_L` | 16 bits | `0xFFFF` | 0 (write-only) |
| `0x02A`, `0x02E`, `0x03A`, `0x03E` | `BGnX_H`, `BGnY_H` | 12 bits | `0x0FFF` | 0 (write-only) |
| `0x040`–`0x046` | `WINnH`, `WINnV` | 16 bits | `0xFFFF` | 0 (write-only) |
| `0x048`, `0x04A` | `WININ`, `WINOUT` | 16 bits | `0x3F3F` | the stored value |
| `0x04C` | `MOSAIC` | 16 bits | `0xFFFF` | 0 (write-only) |
| `0x04E` | not used | nothing | none | 0 |
| `0x050` | `BLDCNT` | 16 bits | `0x3FFF` | the stored value |
| `0x052` | `BLDALPHA` | 16 bits | `0x1F1F` | the stored value |
| `0x054` | `BLDY` | 5 bits | `0x001F` | 0 (write-only) |
| `0x056` | not used | nothing | none | 0 |

The masks follow GBATEK's "not used" bits. Whether unused bits are dropped or stored and read
back (`BGnCNT` 4–5, green swap 1–15): *verify*; dropping them is the emulators' common choice
and matches `DISPSTAT`'s existing `merge_writable`.

**Writes go through the existing path.** `io_write16` already splits a word write into two
halfwords and gives each a `ByteMask`, and `merge_writable(old, value, writable)` keeps both the
byte lanes and the writable bits. A byte write changes one byte, a word write to `BG2X` sets
`_L` and `_H`. Nothing PPU-specific.

**Reads of write-only registers** follow the IO decoder (`bus.md`): a word with no readable half
is open bus, and a write-only half inside a word that answers reads 0. The stored value is never
what a read returns.

### The three exceptions

1. **`DISPCNT` bit 3: writable only by BIOS code.** The BIOS read protection already knows
   whether the CPU is running in the BIOS: `BusLatches` records it on every fetch (`in_bios`,
   `bus_latch.rs`). Lift it into a getter and pass it to the write, so the writable mask is
   `0xFFFF` from the BIOS and `0xFFF7` otherwise. Edge cases, *verify*: a DMA started from BIOS
   code (`in_bios` is the CPU's last fetch, not the DMA's), and debugger pokes (not BIOS).
2. **The affine reference points have an internal copy.** Each of `BG2X`, `BG2Y`, `BG3X`, `BG3Y`
   is two values: the register (as written, the mechanics above) and the **internal copy** the
   PPU draws from. Model both now as a pair of fields. *When* the copy is updated (each VBlank,
   on a write, advanced each line) is the interpreting pass's side effect, punted; for now a
   write only sets the register.
3. **`DISPSTAT`'s flags and `VCOUNT` are worked out, not stored.** `DISPSTAT`'s writable bits
   (the enables and LYC) are ordinary storage in the register file; a read ORs in the three
   flags from the timing state. `VCOUNT` stores nothing and drops writes; a read returns the
   current line. (They used to live in `ppu.rs` apart from the register file, as
   `dispstat_control`; folded in so everything a program wrote is in one place, and the timing
   code reads its enables and LYC with `Field`s, as rendering will read everything else.)

### Storage: a register file, not a field per register

With the meaning punted, most of the block is the same thing repeated: a halfword, a writable
mask, readable or not. So:

```rust
/// The LCD registers from DISPCNT to BLDY, as written (`0x000`..`0x058`, one per halfword).
registers: [u16; 0x58 / 2],
/// Per halfword: the bits a write changes, and whether a read returns them.
const WRITABLE: [u16; 0x58 / 2] = [...];
const READABLE: [bool; 0x58 / 2] = [...];
/// The affine reference points the PPU draws from (BG2X, BG2Y, BG3X, BG3Y).
internal_reference: [i32; 4],
```

- Reading is `if READABLE[i] { registers[i] } else { 0 }`, writing is
  `registers[i] = mask.merge_writable(registers[i], value, WRITABLE[i])`, with `DISPCNT`'s bit 3
  (exception 1) and the reads of `DISPSTAT` / `VCOUNT` (exception 3) as the only special arms.
- The tables are written out once, from the mechanics table above, with `const` assertions for
  the masks the way `CONTROL_BITS` is checked in the keypad and timers.
- The interpreting pass reads fields from `registers` with `Field` constants (`BG_MODE`,
  `FORCED_BLANK`, ...), and can move a register into its own typed field if that reads better.
- `Owner::Ppu` grows from `DISPSTAT | VCOUNT` to the whole range `0x000..0x058`, so nothing in
  it is unused any more.

**Done** as sketched: `LAYOUT` is one `Register` per halfword (`ReadWrite(bits)`,
`WriteOnly(bits)`, `Unused`, or `Computed` for `VCOUNT`; `DISPSTAT` is `ReadWrite`), the masks derived from
`Field`s and checked by `const` assertions against the table above. `stored` keeps every
halfword's writable bits, readable or not (the drawing will need the write-only ones).
`internal_reference` exists and stays 0 until the interpreting pass. `DISPCNT`'s CGB bit uses
`BusLatches::in_bios()`, passed through `Ppu::write` as `from_bios`. The tests (`ppu/registers/
tests.rs`) check each halfword against values written out from the table, not from the
masks.

## Fields, for the second pass (interpreting)

### `DISPCNT` (`0x000`, R/W)

| Bits | Field |
|---|---|
| 0–2 | BG mode, 0–5 (6, 7 "Prohibited") |
| 3 | CGB mode: "can be set only by BIOS opcodes" |
| 4 | frame select, for the bitmap modes 4 and 5 |
| 5 | HBlank interval free: OAM accessible during HBlank |
| 6 | OBJ tile mapping: 0 two-dimensional, 1 one-dimensional |
| 7 | forced blank |
| 8–12 | show BG0–BG3, OBJ |
| 13–15 | show window 0, window 1, the OBJ window |

- **Bit 3 isn't writable by programs**: only code running in the BIOS can set it (it switches
  to the Game Boy Color mode, which isn't emulated). So writes from anywhere else leave it
  unchanged. What a read returns, and whether a BIOS write should be honoured: *verify*.
- **Modes 6 and 7** are "prohibited": stored, but what the PPU draws in them is *verify*
  (emulators show nothing).
- **Forced blank** (bit 7) "causes the video controller to display white lines, and all VRAM,
  Palette RAM, and OAM may be accessed". Whether `DISPSTAT`'s flags and the blanking interrupts
  carry on during it: not in GBATEK, *verify* (they're timing, not drawing, so probably yes).
  Leaving forced blank restarts the display after "two vertical lines" (GBATEK quotes this
  and adds "What ?"): *verify*.
- **Bit 5** trades sprite drawing time for OAM access: 1210 OBJ cycles per line when clear, 954
  when set (fewer sprites fit on a line).
- **Layer enables combine with the windows**: a layer shows only where its `DISPCNT` bit and the
  window's `WININ` / `WINOUT` bit both allow it.

### Green swap (`0x002`, R/W)

Bit 0: swap the green of each pair of pixels, after the layers are combined. Bits 1–15 not
used. Undocumented by Nintendo, and unused by games as far as anyone knows. Store bit 0;
drawing it is cheap if ever wanted. Whether bits 1–15 read back: *verify*.

### `DISPSTAT` (`0x004`) and `VCOUNT` (`0x006`): done

Already implemented, with these rules:

- `DISPSTAT` bits 0–2 (VBlank, HBlank, VCount match) are **read-only**, made from the PPU's
  state; 3–5 (their IRQ enables) and 8–15 (the line to match) are writable; 6–7 read 0.
- VBlank is set on lines 160–226, **not 227**. HBlank is set on every line, VBlank lines
  included: "The H-Blank conditions are generated once per scanline, including for the
  'hidden' scanlines during V-Blank."
- **HBlank interrupts during VBlank: open.** The current code requests them on every line
  (following the sentence above), while the summary of GBATEK this was drafted from also says
  no HBlank interrupts happen inside VBlank (possibly from the NDS text). Re-read the exact
  wording, and check another emulator, before changing anything. (HBlank *DMA* is already
  limited to the visible lines.)
- `VCOUNT` is read-only: bits 0–7 the line, 0–227; 8–15 read 0.
- **When the HBlank flag goes up**: GBATEK says "the H-Blank flag is '0' for a total of 1006
  cycles", which puts it 46 cycles after HBlank starts (dot 960, where the DMA and interrupt
  happen). The current code sets it at 960. *verify*, and decide whether to model it.

### `BG0CNT`–`BG3CNT` (`0x008`–`0x00E`, R/W)

| Bits | Field |
|---|---|
| 0–1 | priority, 0 (highest) to 3 |
| 2–3 | tile data base, in 16 KB blocks |
| 4–5 | not used, "must be zero" |
| 6 | mosaic |
| 7 | colours: 0 16 colours × 16 palettes, 1 256 colours × 1 |
| 8–12 | map base, in 2 KB blocks |
| 13 | BG0 / BG1: not used. BG2 / BG3: area overflow, 0 transparent, 1 wraparound |
| 14–15 | size: text 256×256, 512×256, 256×512, 512×512; affine 128², 256², 512², 1024² |

- **Not every background exists in every mode**: BG0 and BG1 in modes 0–1, BG2 in 0–2 (and
  as the bitmap in 3–5), BG3 in 0 and 2. The registers are always there; the mode decides which
  are drawn.
- **Bit 13 depends on the background**: BG0 / BG1 don't have it (*verify* that it reads 0, as
  emulators mask it); BG2 / BG3 do, but it only matters in their affine modes (1 and 2):
  bitmap modes always treat outside the picture as transparent.
- **The size bits mean different sizes** in text and affine modes. Same bits, the mode decides.
- Bits 4–5: whether they're stored and read back: *verify*.

### Scrolling: `BG0HOFS`–`BG3VOFS` (`0x010`–`0x01E`, W)

Bits 0–8: the offset, 0–511. Bits 9–15 not used. **Write-only.** Only text backgrounds scroll
this way: "In other BG modes ... above registers are ignored" (affine backgrounds use their
reference points instead).

### Affine: `BG2PA`–`BG2PD`, `BG3PA`–`BG3PD` (`0x020`–`0x026`, `0x030`–`0x036`, W)

The 2×2 matrix mapping screen to background coordinates: PA (dx along a line), PB (dx per
line), PC (dy along a line), PD (dy per line). Each **signed 8.8 fixed point**: bits 0–7 the
fraction, 8–14 the integer, 15 the sign. **Write-only.**

### Affine: `BG2X`, `BG2Y`, `BG3X`, `BG3Y` (`0x028`–`0x03C`, W, 32-bit)

The most unusual registers here:

- **A 28-bit signed 20.8 fixed point**: bits 0–7 the fraction, 8–26 the integer, 27 the sign,
  28–31 ignored ("Normal signed 32bit values may be written ... the value will be cut-down to
  28bits"). So it's a 32-bit register but sign-extends from bit 27.
- **Written in halves**: `_L` (bits 0–15) at the address, `_H` (bits 16–27) two bytes up. A
  word write sets both; a halfword write sets one half. **Write-only.**
- **What's written isn't what's used.** Each has an **internal copy** the PPU draws from:
  - **copied from the register during each VBlank**, the origin for line 0 (on which line
    exactly: not in GBATEK, *verify*; emulators do it at VBlank start, line 160);
  - **advanced after every line** by PB (X) or PD (Y): that's how one matrix draws a rotated
    frame;
  - **a write outside VBlank copies at once**: "the new value specifies the origin of the
    <current> scanline". Games use this for per-line effects (an HBlank DMA rewriting `BG2X`
    each line).
- So the PPU's state includes two values per reference point (the register and the internal
  copy), and a write has a side effect beyond storing. Whether writing one half copies the
  whole register (both halves) into the internal copy: *verify* (emulators do).

### Windows: `WIN0H`, `WIN1H`, `WIN0V`, `WIN1V` (`0x040`–`0x046`, W)

| Register | Bits 0–7 | Bits 8–15 |
|---|---|---|
| `WINnH` | X2: right edge **plus 1** | X1: left edge |
| `WINnV` | Y2: bottom edge **plus 1** | Y1: top edge |

- **Write-only.**
- **The far edge is exclusive** (plus 1): a window from x 10 to 19 is X1 = 10, X2 = 20.
- **"Garbage" values**: "X2>240 or X1>X2 are interpreted as X2=240", and likewise
  "Y2>160 or Y1>Y2 are interpreted as Y2=160". GBATEK gives no rule for X1 > 240 or Y1 > 160.
  Emulators differ here (some wrap the window round the screen edge when X1 > X2), *verify*:
  test ROMs exist for it.

### `WININ`, `WINOUT` (`0x048`, `0x04A`, R/W)

| Bits | `WININ` | `WINOUT` |
|---|---|---|
| 0–3 | window 0: BG0–BG3 shown | outside: BG0–BG3 shown |
| 4 | window 0: OBJ shown | outside: OBJ shown |
| 5 | window 0: colour effect allowed | outside: colour effect allowed |
| 6–7 | not used | not used |
| 8–11 | window 1: BG0–BG3 shown | OBJ window: BG0–BG3 shown |
| 12 | window 1: OBJ shown | OBJ window: OBJ shown |
| 13 | window 1: colour effect allowed | OBJ window: colour effect allowed |
| 14–15 | not used | not used |

- **Priority**: window 0 over window 1 over the OBJ window over outside.
- **The OBJ window** is the shape of the sprites marked as window sprites; it needs both
  `DISPCNT` bit 12 (OBJ) and bit 15.
- Bits 6–7 and 14–15: stored or reading 0: *verify* (emulators read 0).

### `MOSAIC` (`0x04C`, W)

| Bits | Field |
|---|---|
| 0–3 | BG horizontal size **minus 1** |
| 4–7 | BG vertical size minus 1 |
| 8–11 | OBJ horizontal size minus 1 |
| 12–15 | OBJ vertical size minus 1 |

- **Write-only.**
- **Stored minus 1**: "When setting H-Size to 5, then pixels 0-5 of each display row are
  colorized as pixel 0" (blocks of 6). All zero: blocks of 1, so no visible mosaic.
- Applies only to the backgrounds and sprites whose own mosaic bit is set.

### `BLDCNT` (`0x050`, R/W)

| Bits | Field |
|---|---|
| 0–5 | first target: BG0, BG1, BG2, BG3, OBJ, backdrop |
| 6–7 | effect: 0 none, 1 alpha blend, 2 brighten, 3 darken |
| 8–13 | second target: same layers |
| 14–15 | not used |

### `BLDALPHA` (`0x052`, R/W)

- Bits 0–4: EVA (the first target's weight), 8–12: EVB (the second's). 5–7, 13–15 not used.
- **Clamped when used, not when stored**: "0..16 = 0/16..16/16, 17..31=16/16". A write of 20
  reads back as 20 (it's stored as written, *verify*) but blends as 16.
- Result: `min(31, first × EVA + second × EVB)` per colour channel, in sixteenths.
- **Access is contradictory in GBATEK**: the heading says "(R/W) (not W)". The I/O map says R/W,
  so R/W, *verify*.

### `BLDY` (`0x054`, W)

- Bits 0–4: EVY, clamped the same way (17–31 act as 16). 5–15 not used.
- **Write-only** (GBATEK's heading: "(W) (not R/W)").
- Brighten: `I + (31 − I) × EVY`; darken: `I − I × EVY`, in sixteenths.

## Reading the write-only registers

GBATEK's rule ("Reading from Unused or Write-Only I/O Ports"), quoted verbatim:

> Works like above Unused Memory when the entire 32bit memory fragment is Unused (eg. 0E0h)
> and/or Write-Only (eg. DMA0SAD). And otherwise, returns zero if the lower 16bit fragment is
> readable (eg. 04Ch=MOSAIC, 04Eh=NOTUSED/ZERO).

Read as a per-**32-bit word** rule:

- **The whole word unused or write-only** (e.g. `DMA0SAD`): reads like unused memory, which is
  **open bus** (`bus.md`).
- **Otherwise**: the unused or write-only half "returns zero".

Two defects in the source, kept here so the `*verify*` below has its reason:

- **The example contradicts the rule.** The `0x04C` word (write-only `MOSAIC` beside unused
  `0x04E`) is wholly write-only/unused, so the rule says open bus, yet the example labels `0x04E`
  zero.
- **"the lower 16bit fragment is readable" is too narrow.** It doesn't cover `0x0B8` (lower
  `CNT_L` write-only, upper `CNT_H` readable); emulators treat any readable half as making the
  other read 0.

Applied to the LCD block:

| Word | Halves | Reads |
|---|---|---|
| `0x000` | `DISPCNT`, green swap | both readable |
| `0x004` | `DISPSTAT`, `VCOUNT` | both readable |
| `0x008`, `0x00C` | `BGnCNT` | readable |
| `0x010`–`0x01C` | scroll | **open bus** (all write-only) |
| `0x020`–`0x03C` | affine | **open bus** |
| `0x040`, `0x044` | window edges | **open bus** |
| `0x048` | `WININ`, `WINOUT` | readable |
| `0x04C` | `MOSAIC`, unused | **contradictory**: both halves are write-only or unused, so open bus by the rule; but GBATEK's own example says "04Ch=MOSAIC, 04Eh=NOTUSED/ZERO" under "returns zero". *verify* |
| `0x050` | `BLDCNT`, `BLDALPHA` | readable |
| `0x054` | `BLDY`, unused | **open bus** |

What this means for the emulator: the write-only registers are **write-only for real**. Their
values are kept for drawing, but a read doesn't return them: the whole word is open bus
(`bus.md`, "IO is a decoder, not a float"), which `hardware/io.rs` implements.

The rest of GBATEK's section (what "unused memory" returns, and that the whole thing is databus
traces) is now in `bus.md`, "Open bus"; it also notes there that an `LDR` — or a DMA move — can
overwrite the prefetched value, so reads other than fetches do drive the lines.

## Byte writes

GBATEK gives **no special rule** for byte writes to the LCD registers, so a byte write changes
one byte, as for other IO (the `ByteMask` path). Two consequences worth knowing:

- **The reference points** can be written a byte at a time; each byte write is a write, so each
  copies to the internal register (outside VBlank), with the other bytes as they were.
- **Window edges** pack two coordinates per halfword: a byte write sets one coordinate.

(Byte writes to **video memory** are special, but that's the next section's business: ignored
for OAM and OBJ VRAM, and written to both bytes for BG VRAM and the palette. The bus already
handles some of this, `bus.md`.)

## Summary: the oddities

1. **Read-only bits**: `DISPSTAT` 0–2, all of `VCOUNT` (done).
2. **Write-only registers**, reading as open bus or 0 by GBATEK's per-word rule: scroll, affine,
   window edges, `MOSAIC`, `BLDY`.
3. **A bit only the BIOS can write**: `DISPCNT` bit 3.
4. **Bits whose meaning depends on the background or the mode**: `BGnCNT` 13 (BG2 / BG3
   only), 14–15 (text vs affine sizes); `DISPCNT` 4 (bitmap modes only); scroll registers
   (text backgrounds only).
5. **A 28-bit signed value in a 32-bit register**: the reference points.
6. **Writes with side effects**: the reference points copy into their internal registers at
   once (outside VBlank), and are re-copied during each VBlank and advanced each line.
7. **Values stored minus 1, or with an exclusive edge**: `MOSAIC`; `WINnH` / `WINnV` X2 and Y2.
8. **Values clamped when used**: `BLDALPHA`, `BLDY` (17–31 act as 16); window edges past the
   screen or reversed.
9. **GBATEK contradicting itself**: `BLDALPHA`'s access, `MOSAIC`'s read, the HBlank flag's
   timing.

## Rendering: one renderer, three ways to drive it

How the picture gets drawn, and how that's tested. The drawing itself (backgrounds, sprites,
windows, effects) comes in later sections; this is the frame it sits in.

### What the hardware does

- **The output is per pixel**: one pixel every 4 cycles, 308 pixel slots per line (1232
  cycles), the first 240 visible; HBlank starts at cycle 960 (240 × 4). 228 lines per frame,
  the first 160 visible.
- **But the PPU works in lines too**, not only the emulator:
  - **sprites are drawn a line ahead**, into a line buffer: during line N the PPU evaluates
    and draws the sprites for line N+1 (hence `DISPCNT` bit 5's OBJ cycle budget, *per line*:
    1210 or 954 cycles);
  - **the affine reference points' internal copies** advance once per line, by PB and PD;
  - **HBlank and VBlank** come from the PPU's own counters, and it acts on them itself (the
    reference point reload, the sprite line buffer), not only by sending them out.
- **Mid-line changes are rare in practice.** A program can't tell where the PPU is within a
  line, except by the HBlank flag and interrupt, so it can only change PPU state mid-line by
  counting cycles. Nearly all raster effects (per-line scrolling, affine wobble, colour
  gradients) are written during HBlank, by HBlank DMA or an HBlank IRQ. Mid-line effects exist
  in a few demos and in test ROMs.

Naming, to settle before writing the renderer: the code's `DOTS_PER_LINE = 1232` and
`HBLANK_START_DOT = 960` count **cycles**, while GBATEK's "dots" are pixel slots (308 per line).
Renaming to `CYCLES_PER_LINE` / `HBLANK_START_CYCLE` frees "dot" or "pixel" for the renderer's
x positions.

### One renderer

The core is a single function: **draw pixels `from..to` of the current line, using the state
as it is now.** It doesn't know when it's called or why. Everything about *when* is the
driver's business, and there are three drivers:

| Driver | When it draws | Role |
|---|---|---|
| **Per pixel** | after every cycle, up to the pixel the PPU has reached: each pixel sees the registers as they are at its own time | **the reference**: slow, tests only |
| **Catch-up** | just before any write to video state, up to the current pixel (with the old state); the rest of the line at HBlank start | **the real one**: pixel-accurate, close to line cost (writes mid-line are rare) |
| **Line** | the whole line at HBlank start, nothing in between | catch-up with no triggers: a cheaper option, if ever wanted |

The idea of catch-up is NanoBoyAdvance's (as described by its author; *verify* the details
when implementing): don't step the PPU pixel by pixel, keep track of how far the current line
is drawn, and catch up only when something is about to change.

**Drawing at HBlank start comes before the HBlank DMA.** Inside the existing `HBlankStart`
handler: draw the rest of line N first, then `signals.dma.trigger(HBlank)`. A DMA writing
`BG0HOFS` then affects line N+1, as on hardware. Drawing after the DMA (or at the start of the
line) puts every per-line effect one line off: the classic line-renderer bug.

### Equivalence testing

The same pattern as the timing modes (`Timing::Scheduling` vs `Polling`: one counts every
cycle, the other predicts, and they must agree):

- **Per pixel = catch-up, always.** Same frame, pixel for pixel, whatever the program does,
  mid-line writes included. This is what makes catch-up trustworthy.
- **Line = per pixel, only for programs with no mid-line writes** (every video write during
  HBlank or VBlank). That's all that can be said of a line renderer, and it can't be tested any
  other way: there's no reference for "what a line renderer should show" when a write lands
  mid-line, except that it's wrong.

**What per pixel vs catch-up checks is the trigger list, not the pixel maths.** The drawing
function is shared, so it gives the same answer under both drivers whether it's right or not.
What can differ is catch-up *missing a trigger*: forgetting palette writes, DMA writes into
VRAM, byte writes to OAM, a register written by halves. Then that pixel is drawn with stale
state, and a test with a write in the middle of a line shows it at once. That's catch-up's most
likely bug, so this is the right test for it. **The pixel maths needs its own tests**:
hand-worked pixels per feature, and test ROMs once the frontend can show them.

### Which state is read when

"Per pixel" is a **model** of the hardware, not the hardware: not everything is read at the
pixel it affects. The reference has to encode the rules, and catch-up has to follow the same
ones (the equivalence test then checks they agree; whether the rules match the hardware is a
question for test ROMs):

| State | Read | So a mid-line write |
|---|---|---|
| backgrounds (control, scroll, tile and map data in VRAM), palette, windows, colour effects | at each pixel | changes the rest of this line |
| OAM, and sprite tile data | a line ahead, into the sprite line buffer | changes the next line (*verify*: whether the buffer is filled across the whole previous line, so a write's effect depends on where in line N it lands) |
| the affine reference points' internal copies | per line (advanced by PB / PD), and at once on a register write | changes the origin from this line's next pixel (*verify*) |
| `DISPCNT`'s mode | at each pixel (*verify*: mid-line mode changes are the most obscure case) | changes the rest of this line |

### How it fits what exists

- **A setting next to `Timing`**: `Rendering::{PerPixel, CatchUp}` (and `Line` if it's ever
  worth having), chosen at construction (`Hardware::with_rendering`; a `Gba` constructor when
  a test needs one). The per-pixel driver is test-only, like the polling mode is mostly for
  checking. **Done**, `CatchUp` the default (and drawing nothing until it's built).
- **The per-pixel driver is a PPU event, `PpuEvent::Pixel`**, **done** (`ppu/render.rs`):
  - **Pixel `x`'s time is the end of its cycles**, `line start + 4 (x + 1)`: dots 4, 8, …, 960.
    Each `Pixel` draws the next pixel from the state as it is then, on visible lines only
    (`pixels_drawn` counts the line's pixels; `LineEnd` resets it; polling's own clock,
    `poll_dot`, is a different thing: it runs ahead of the handlers and is never read by them).
  - **Both timing modes**: scheduling queues the line's first `Pixel` with its other events
    and each `Pixel` queues the next until 240; polling pushes one every 4 dots. So four
    combinations (two timings × two renderings) must draw the same frames.
  - **The order of `Pixel` and `HBlankStart` at dot 960 matters, for the sprites**: with
    `DISPCNT` bit 5, `HBlankStart` replaces the sprite line buffer with the next line's, so
    the last pixel (also due at dot 960) must be drawn first: `Pixel` is declared first.
    Tested by a sprite ending on a line under pixel 239 (a deliberate break moving `Pixel`
    last fails it). Before the sprites it didn't matter: the HBlank DMA moves nothing until
    every event due has run, and each of its writes is a sync point besides (tested end to
    end: an HBlank DMA writing the backdrop changes the next line, not its own).
  - **Which pixels a write reaches**: events due at a write's time run before it, so a write
    at `line start + 4k` reaches pixels `k` onwards (one cycle earlier reaches pixel `k − 1`
    too). Catch-up must reach the same pixels; the equivalence test pins it. The hardware's
    real pipeline delay is a later, shared offset (*verify*).
- **The catch-up driver**, **done** (`Ppu::catch_up`, `ppu/render.rs`):
  - **Where the beam is**, in both timing modes: `now - line_start`. `LineEnd` records
    `line_start` from the event's own time, which handlers now get as `Signals::at` (the time
    it was due, not the later sync point: the same in both modes, so not a prediction).
  - **Pixels due by `now`**: the first `(now - line_start) / 4`, capped at 240, matching the
    per-pixel driver's times. Catch-up draws `pixels_drawn..due` and moves `pixels_drawn` on.
  - **Triggers**: `Ppu::write` (any LCD register) and `Ppu::write_video` (palette, VRAM,
    OAM) catch up before storing, both given `now`; `HBlankStart` catches up to the end of
    the line. Visible lines only; nothing in per-pixel mode.
  - **It relies on the sync point** below: with the events due by `now` run, `line_start` is
    this line's. (`poke` writes without one; a poke across a line boundary would draw the
    old line's rest instead. Debugging only.)
  - **Tests**: the per-pixel tests all run under catch-up too, an LCD register write draws
    exactly up to the beam, and random backdrop writes over two frames give the same frames
    in all four combinations as per pixel under scheduling.
- **Video writes are sync points**, **done**: `Hardware::write` runs due events before a
  palette, VRAM or OAM write, as it already did before IO. Otherwise a `Pixel` that fell due
  partway through an instruction would run after that instruction's write and see the new
  value. In every mode, not only per pixel: one rule. Running due events earlier should
  change nothing else (the CPU only acts on interrupts and DMA between instructions), and the
  existing tests all pass with it; the timeline does now record those events before the
  write rather than after the instruction.
- **Catch-up's trigger is two doors into the PPU**: before a write to the LCD registers
  (`Ppu::write`) or to the palette, VRAM or OAM (`Ppu::write_video`) lands, draw up to the
  current pixel. Every write reaches video state through one of the two (the CPU, DMA, and
  `poke` all go through `store_at`), so the hook can't be bypassed. It doesn't care which
  register or address: any write to video state is a reason to catch up, which keeps the list
  short and hard to get wrong. Both will need the current time (`scheduler.now`) passed in.
- **The timing stays as it is**: events in scheduling mode, counting cycles in polling mode.
  Drawing hangs off `HBlankStart` (and, per pixel, off each cycle), so both timing modes draw
  the same frames at the same times, and the existing timing equivalence tests cover the
  renderer too: four combinations, one answer.
- **The frame**: a 240 × 160 buffer of 15-bit colours. The buffer itself is **done**
  (`ppu/frame.rs`, `Frame`): BGR555 pixels row by row, `pixel` / `set_pixel` (dropping bit 15,
  so frames that look the same compare equal) / `line` / `pixels`, bounds-checked; held by the
  PPU as the frame being drawn.
- **One buffer, no finished-frame swap**, **done** (`Gba::frame()`, exported with `Frame`).
  The hardware has no framebuffer to swap (GBATEK's GBA chapters have none: the PPU sends
  each pixel to the LCD as it's made; `DISPCNT` bit 4's "Frame Select" is the game's own page
  flipping between two bitmaps in VRAM, read by the bitmap modes, a different thing). So the
  host reads the one buffer being drawn:
  - **Complete when `run_frame` returns**: VBlank has started, and nothing visible is drawn
    again until line 0. A frontend that runs a frame then blits always sees a whole picture.
  - **Mid-frame, it shows where the beam is**: every pixel the beam has passed is this
    frame's, the rest the previous frame's. A debugger shows the machine as it is; a "last
    finished frame" copy would hide what's being drawn. `frame()` is `&mut` because it
    catches up to the beam first (catch-up draws lazily, and nothing may have forced it this
    line); drawing early gives what drawing later would, so it changes nothing else. It
    relies on `Gba` stopping only at sync points (each step ends with one).
  - **If a frontend ever runs the emulation on its own thread**, it copies the frame after
    `run_frame` (76.8 KB): the copy is the frontend's business, not the core's.

### Video memory lives in the PPU

Palette RAM, VRAM and OAM moved from `Hardware` into `Ppu` (`VideoMemory`, in
`ppu/video_memory.rs`), **done**. With them went their bus quirks: VRAM's 96 KB mirrored in a
128 KB period, byte writes doubled to both halves in the palette and background VRAM, byte
writes ignored in object VRAM and OAM. `Hardware`'s `load` / `store_at` hand those regions to
`Ppu::read_video` / `Ppu::write_video` with the offset the memory map gives; the bus
behaviour is unchanged, and the existing bus tests (`hardware/tests.rs`) cover it.

Why: the renderer reads the three memories together with the LCD registers, so with all of
them in `Ppu` a draw is `&mut self` and nothing more. And every write to them now passes
through the PPU, which is where catch-up hooks in ("How it fits what exists", above).

Not taken: leaving them in `Hardware` and passing three slices into every PPU call that draws
(`on_event`, catch-up). That keeps `hardware.rs` still, but threads the same arguments through
a growing set of signatures, and the write hook would live in `Hardware`, apart from the
state it protects.

Still open: `VRAM_OBJ_START` is fixed at `0x10000`; in the bitmap modes (3–5) the background
area runs to `0x14000`, so the byte-write rule should follow `DISPCNT`'s mode (TODO in the
code). Now that the memory and `DISPCNT` are in the same place, that's a local change.

### Open

- Forced blank: what's drawn (white, per GBATEK), and whether catch-up needs a trigger on
  leaving it ("two vertical lines" later, *verify*).
- **Layer toggles**: hiding a layer (BG0–BG3, OBJ) is a debug view switch, not a register. The
  PPU keeps a `hidden` set and `draw` removes those layers from `DISPCNT`'s shown set (so a
  hidden OBJ takes the OBJ window with it); `Gba::set_layer_hidden` exposes it (`debugging.md`).
  Like a write to video state, the setter **catches up first**, so a mid-line toggle leaves the
  pixels before it alone and the two drivers agree. It's part of the state, so a save state
  records what was on screen.
- Writes during HBlank to state read "at each pixel": nothing left to draw on that line, so
  catch-up has nothing to do; the next line sees the write. Right by construction, but worth a
  test (it's the common case).
- The sprite line buffer's exact timing, above: the part most likely to need test ROMs.

## Layers and the compositor

How the drawing splits, inside the "draw pixels `from..to`" function: **layers** that each draw
on their own, and a **compositor** that decides what's seen. The layers stay simple (fetch a
tile, look up a colour); every rule about what covers what lives in one place.

### What's on the screen

- **Five layers**, the ones `DISPCNT` bits 8–12 enable: BG0, BG1, BG2, BG3, and **OBJ** (all
  sprites, composited into one layer first, below).
- **The backdrop**: palette entry 0, shown where every layer is transparent. Not a layer (it
  can't be turned off and isn't drawn), but a **candidate** like one: always at the bottom, and
  a possible blending target (`BLDCNT` bits 5 and 13).
- **Windows aren't layers**: they're masks saying which layers may show at a pixel, and whether
  colour effects apply there. The OBJ window is shaped by sprites marked as window sprites,
  which are never drawn themselves.

So a pixel has **at most six candidates** (four backgrounds, OBJ, the backdrop), fewer in most
modes:

| Mode | Backgrounds | Candidates (with OBJ and the backdrop) |
|---|---|---|
| 0 | BG0–BG3, all text | 6 |
| 1 | BG0, BG1 text; BG2 affine | 5 |
| 2 | BG2, BG3 affine | 4 |
| 3–5 | BG2 as a bitmap | 3 |

### The layers: simple on purpose

Each enabled background draws its pixels for `from..to` into a **line buffer** of 240 entries,
and so does OBJ. An entry is either transparent, or a colour with its priority (and, for OBJ,
flags: semi-transparent, ...). A layer knows nothing about the other layers, the windows or
blending.

**OBJ is composited on its own first**, which is why it's one candidate and not one per sprite:
where sprites overlap, the sprite stage decides which one's pixel goes in the OBJ line buffer,
and that one pixel then competes with the backgrounds using its own priority. Sprite against
sprite is a different rule from layer against layer (OAM index alone decides, priority plays
no part), so it's kept out of the compositor: "The sprite stage", below. GBATEK ("LCD I/O Color
Special Effects", "The OBJ Layer"): "the display controller computes the OBJ priority ordering,
and isolates the top-most OBJ pixel ... alpha blending and semi-transparency can be used for
OBJ-to-BG or BG-to-OBJ, but not for OBJ-to-OBJ." So one OBJ pixel per `x` is all the compositor
ever needs.

### The compositor

For each `x`:

1. **Windows**: which layers are allowed here, and whether effects are (window 0 over window 1
   over the OBJ window over outside).
2. **Order**: walk the candidates front to back, keeping the **top two opaque pixels** (the
   backdrop is always opaque, so there's always an answer).
3. **Effect**: alpha blend (the top two, when `BLDCNT`'s target bits allow both; a
   semi-transparent sprite on top forces it), brighten or darken (the top one), or none.
4. **Write** the result into the `Frame`.

The ordering rules:

- **Lower priority numbers are in front**, 0 to 3: a background's from `BGnCNT` bits 0–1, a
  sprite's from its OAM entry.
- **Ties: OBJ in front of backgrounds, then the lower background number.** The sort key is
  `(priority, OBJ first, background number)`.
- **The backdrop is always last.**
- **Two, not one**: blending needs the pixel directly under the top one, so the walk keeps going
  after the first opaque pixel.

### Not a priority queue: a sorted list, per stretch

At most six candidates, so a heap would be overkill. And most of the order doesn't change
across a line: **the backgrounds' order** depends only on `DISPCNT` (mode, enables) and the
`BGnCNT` priorities. So:

- **Sort the enabled backgrounds once per stretch** of pixels (each `from..to` the drivers ask
  for), from the registers as they are.
- **Per pixel, place the OBJ pixel** (its priority comes from whichever sprite won that pixel)
  into that order, and walk it. A couple of comparisons.

**Per stretch, not cached across stretches**: catch-up already starts a new stretch whenever
video state is written ("draw up to here with the old state, then apply the write"). Sorting at
the start of each stretch means a stretch can never span a change of order, by construction:
there's no invalidation list to keep, and so none to get wrong. Sorting at most four backgrounds
per stretch costs nothing.

### Equivalence testing, for free

With the order worked out per stretch, the renderer's existing comparison ("Equivalence
testing", above) covers the compositor's ordering with no new machinery:

- **Per pixel**: every stretch is one pixel, so the order is re-sorted at every pixel. The
  reference: "the queue per pixel".
- **Catch-up**: sorted once per stretch, switching where a write lands mid-line.
- **The frames must match.**

The tests that exercise it are programs changing ordering state partway along a line (timed by
counting cycles): a `BGnCNT` priority rewritten (BG1 jumping in front of BG0 at pixel 100), a
layer switched on or off in `DISPCNT`, a window edge moved or `WININ` / `WINOUT` changed,
`BLDCNT`'s targets changed, the mode itself. And randomised: random registers, random write
times, compare frames, as the timers' `both_modes_agree_under_random_writes` does.

What this comparison doesn't check: the OBJ pixel's priority is placed per pixel under both
drivers, and the rules themselves are shared code. Those get **the compositor's own unit
tests, on made-up layer pixels**, no VRAM, tiles or registers involved:

- BG0 and BG1 both priority 2: BG0 in front (the tie).
- A sprite and a background, both priority 1: the sprite in front.
- An OBJ pixel of priority 3 under a priority-1 background: the background in front (the
  OBJ pixel's priority is whatever the sprite stage handed over; the sprite "hole" itself is
  the sprite stage's test, below).
- Every layer transparent: the backdrop.
- Alpha blending at EVA 8, EVB 8: half of each, per channel; top two only when both are
  targets; a semi-transparent sprite forcing it.
- Brighten / darken at EVY 16 and at 17 (clamped to 16).
- A window hiding a layer: the next candidate shows; effects off inside a window that disables
  them.

If the order were ever cached across stretches instead (for speed), the same check would need a
harness of its own: the compositor with the order recomputed at every pixel, against the cached
one, on random states.

### Testing the ordering in isolation

The ordering is a **pure function**: what it needs is the backgrounds as sorted for this
stretch, the incoming OBJ pixel, and the backdrop colour. No registers, VRAM or `Hardware`:

```rust
/// One candidate at one pixel.
struct Candidate { layer: Layer, priority: u8, color: Option<u16> }   // None: transparent here

/// The enabled backgrounds, front to back: by priority, then background number. Done
/// (`ppu/compositor.rs`): `enabled` may hold OBJ and the backdrop too (they're skipped), so
/// `DISPCNT` bits 8–12 shifted down go in as they are.
fn sort_backgrounds(enabled: Layers, priorities: [u8; 4]) -> BackgroundOrder;

/// The top two opaque candidates, front first: `backgrounds` in their sorted order, the OBJ
/// pixel placed by priority (in front of backgrounds on a tie), the backdrop last (always
/// opaque, so there's always a first).
fn top_two(backgrounds: &[Candidate], obj: Candidate, backdrop: u16) -> (Opaque, Option<Opaque>);
```

The registers are read only when building those inputs, elsewhere. Then the same pattern as
the renderer, at unit size:

- **A naive reference**: every candidate in one list (backgrounds, OBJ, backdrop), sorted whole
  by `(priority, OBJ first, background number)` with the backdrop last, transparent ones
  dropped, the first two taken. Obviously right, obviously slow.
- **Against the real one** (pre-sorted backgrounds, OBJ placed in) **on random inputs**: random
  priorities, transparency, OBJ present or not, ties included. Combinations nobody writes by
  hand; the hand-written cases above stay as readable examples.

**The window mask** is one more input: the layers allowed at this pixel, filtering the
candidates before ordering. A `Layer` enum on the existing `BitSet` fits it:

- bit order `BG0, BG1, BG2, BG3, OBJ, Backdrop` is `BLDCNT`'s first-target bits 0–5 exactly,
  and its second-target bits 8–13 shifted down, so the blend targets are `BitSet<Layer>`
  straight from the register;
- `WININ` / `WINOUT` share bits 0–4, but their bit 5 is "effects allowed", not the backdrop:
  the window's layers are bits 0–4 as a `BitSet<Layer>`, bit 5 read on its own (one comment
  where it's decoded).

A third user of `BitSet` (after interrupts and the keypad), with two registers sharing its
layout.

## Text backgrounds

Mode 0's BG0–BG3, and mode 1's BG0 and BG1: backgrounds drawn from 8 × 8 tiles laid out by a
map. One implementation for all of them. Values from GBATEK ("LCD I/O BG Control", "LCD I/O
BG Scrolling", "LCD VRAM Character Data", "LCD VRAM BG Screen Data Format (BG Map)").

### What one background is set up with

`BGnCNT`:

| Bits | Field | Meaning |
|---|---|---|
| 0–1 | priority | read already (the compositor) |
| 2–3 | character base | where its tiles start: 16 KB steps |
| 6 | mosaic | later |
| 7 | colours | 0: 16 colours × 16 palettes (4 bits a pixel); 1: 256 colours × 1 (8 bits) |
| 8–12 | screen base | where its map starts: 2 KB steps |
| 14–15 | size | 256 × 256, 512 × 256, 256 × 512, 512 × 512 |

and `BGnHOFS` / `BGnVOFS`, the scroll (0–511 each).

### One pixel, screen (x, y) to colour

1. **Scroll**: background position `(x + HOFS, y + VOFS)`, wrapped to the background's size
   ("When the screen is scrolled it'll always wraparound").
2. **Map entry**: the background is made of 32 × 32-tile blocks (256 × 256 pixels, 2 KB),
   SC0–SC3: one block for size 0; two side by side (size 1) or one above the other (size 2);
   four in a 2 × 2 square (size 3, SC0 SC1 above SC2 SC3). Block `n` is at screen base +
   `n`·2 KB; within it, entry `(tile y · 32 + tile x)`, 2 bytes each.
3. **The entry**: tile number (bits 0–9), horizontal flip (10), vertical flip (11), palette
   number (12–15, 16-colour mode only).
4. **Tile pixel**: the position within the tile, mirrored by the flips; the tile at
   character base + tile · 32 bytes (4 bits a pixel) or · 64 (8 bits). 4 bits a pixel: 4
   bytes a row, "the lower 4 bits define the color for the left (!) dot". 8 bits: 8 bytes a
   row, a byte a pixel.
5. **Colour**: index 0 is transparent; otherwise background palette entry `palette · 16 +
   index` (16 colours) or `index` (256).

### How it's built

- **Pure decoding and address arithmetic** (`ppu/text.rs`): `BGnCNT` and the scroll into a
  `TextBackground`; a pixel's map entry address and position in its tile; a map entry's
  fields; a tile pixel's byte and nibble; the palette entry. Unit tested on plain values,
  like `affine.rs`. The VRAM reads stay in a thin layer on top.
- **Per pixel, not per tile**: each pixel does the whole lookup. Hardware fetches a tile row
  at a time; caching rows here would add invalidation to get wrong, and the per-pixel driver
  pins the behaviour already. Speed later, with the equivalence test guarding it.
- **Into the renderer**: `drawn_backgrounds` lets mode 0's BG0–BG3 through, `background_pixel`
  gets a text arm, and `Stretch` grows the four decoded backgrounds, read once a stretch.
  Four layers through `sort_backgrounds` and `top_two`: priority gets real tests at last.

### Open

- **Tile data past 64 KB**: character base 3 with a high tile number reaches past the
  background area into object tile memory. What hardware reads there isn't in the sections
  above. *Verify* (likely transparent; maybe differently for the two colour depths); marked
  in the code, not guessed.
- **Mid-line timing: hardware fetches a tile row at a time, ahead of the beam** (*verify*:
  not in GBATEK; from emulator authors' research, exact slots unconfirmed). Per 8-pixel tile
  of a text background: one map entry read, then the tile row's data (one 32-bit read at 4
  bits a pixel, two at 8), in fixed slots of the line's VRAM schedule a few cycles before
  those pixels are output; the row is then shifted out pixel by pixel. Against our lookup
  at each pixel's own time, that differs only when something changes **mid-tile**, between
  a tile's fetch and its last pixel:
  - a map or tile write mid-tile: hardware shows the old data to the tile's end (and a
    write just before a fetch is seen sooner than the pixel time suggests);
  - a scroll write mid-line: the fine scroll applies to rows already fetched, so tile-edge
    effects a per-pixel lookup won't reproduce exactly.

  When modelled: "read at fetch time" replaces "read at pixel time" for text backgrounds,
  inside the one renderer (fetch slots per background per line), pinned by test ROMs rather
  than guessed; the two drivers still agree with each other, as now. Separately, **caching
  a tile row for speed** (reusing one fetch for its 8 pixels within a stretch, which never
  spans a change) is invisible and needs no hardware facts; the equivalence test guards
  it. Neither is needed yet. Along with the pipeline offset already marked *verify*.
- **Mosaic**: later, as planned for every layer.

### Order of work

1. **The decoding and address arithmetic**, pure, with unit tests: `BGnCNT`'s fields, map
   entries, the map's block layout at all four sizes with scroll and wrap, tile pixel
   addresses with flips at both colour depths, palette entries. **Done** (`ppu/text.rs`:
   `TextBackground::new` and `map_position`, `MapEntry::new`, `flipped` and
   `palette_entry`, `tile_pixel` and `TilePixel::index`; the size field read as two flags,
   bit 14 two blocks across and bit 15 two down). Not called yet: its dead-code warnings go
   with step 2.
2. **One text background drawing**: BG0 in mode 0, through `Hardware`: a tile where its map
   entry puts it, both flips, both colour depths and the palette banks, index 0
   transparent, scrolling and wrapping at each size. **Done**: `Ppu::text_pixel` (`text.rs`)
   reads the map entry, the flipped tile pixel's byte and the palette entry, per pixel;
   `Stretch` decodes all four backgrounds' `BGnCNT` and scroll once a stretch (`hofs` /
   `vofs` give the scroll registers' offsets); `drawn_backgrounds(0)` lets BG0 through. Tests
   through `Hardware`, both renderings, whole screens against pictures worked out in the
   tests: a tile placed by its entry, the four flip combinations, a palette bank, 256
   colours at character base 1, scrolling by (300, 250) wrapping both ways, sizes 1 and 3
   showing SC1–SC3, BG0 hidden. The equivalence test writes `BG0CNT`, BG0's scroll and BG0
   shown at random. As with mode 4, index 0's transparency can't be told from the backdrop
   on screen while BG0 is alone (`palette_entry`'s unit test holds it); step 3's layers
   behind it will show it.
3. **All four, and priority**: overlaps, ties to the lower number, transparent pixels
   showing the layer behind; the equivalence test writing `BGnCNT`, scroll, map and tiles at
   random. **Done**: `drawn_backgrounds` lets mode 0's BG0–BG3 and mode 1's BG0–BG1 through
   (mode 1's BG2, affine, waits for its layer; it has no BG3), all through `text_pixel`.
   Tests, each background's map in its own palette bank so a colour says which background
   it came from: the better priority in front, ties to the lower number, all 24 orders of
   the four (line 0 only: the order doesn't depend on the line), a checkerboard tile's
   transparent pixels showing the background behind (index 0's transparency, on screen at
   last), each background scrolled by its own registers, mode 1's two. The equivalence test
   writes modes 0, 1 and 3–5, any of BG0–BG3 shown, every `BGnCNT` and scroll register.

## Affine tiled backgrounds

Mode 1's BG2, mode 2's BG2 and BG3: tiles laid out by a map, like the text backgrounds,
reached through an affine line, like the bitmap modes. Values from GBATEK ("LCD I/O BG
Control", "LCD I/O BG Rotation/Scaling", "LCD VRAM BG Screen Data Format (BG Map)").

### How they differ from text backgrounds

| | Text | Affine |
|---|---|---|
| Map entry | 2 bytes: tile 0–1023, flips, palette | **1 byte: tile 0–255**; no flips, no palette number |
| Tiles | 16 or 256 colours | **256 colours always** (64 bytes; `BGnCNT` bit 7 ignored) |
| Map shape | 32 × 32-tile blocks, SC0–SC3 | **one square, row by row**: 16, 32, 64 or 128 tiles a side |
| Size (bits 14–15) | two flags | **`128 << size`** pixels square: 128 to 1024 |
| Position | the scroll registers | **the affine line**; the scroll registers "are ignored in Rotation/Scaling and Bitmap modes" |
| Outside the map | always wraps | **`BGnCNT` bit 13** ("Display Area Overflow"): 0 transparent, 1 wraps |

### One pixel, screen x to colour

1. `line.at(x)`: background `(bx, by)` from BG2's or BG3's own affine line (`affine.rs`).
2. **Outside the map**: wrapping, `bx` and `by` modulo the size (a power of two, so a mask,
   right for negatives too); not wrapping, transparent.
3. **Map entry**: the byte at screen base + `(by / 8) · tiles across + bx / 8`: the tile.
4. **Tile pixel**: the byte at character base + tile · 64 + `(by % 8) · 8 + bx % 8`: the
   colour index.
5. **Colour**: index 0 transparent; otherwise background palette entry `index`.

### How it's built

- **Pure decoding and address arithmetic** (`ppu/affine_tiles.rs`): `BGnCNT` into an
  `AffineBackground` (bases shared with the text backgrounds' decoding, size, wrap); a
  background position to its map entry and position in the tile, or `None` outside when not
  wrapping; a tile pixel's byte; the palette entry. Unit tested on plain values.
- **Into the renderer**: `Stretch` gets BG3's affine line beside BG2's; `drawn_backgrounds`
  lets mode 1's BG2 and mode 2's BG2–BG3 through (mode 1 then complete); `background_pixel`
  gets an affine arm.

### Open

- **Fetch timing**: hardware fetches affine backgrounds a pixel at a time, as I understand it
  (each pixel can land in a different tile), so the per-pixel lookup is nearer hardware here
  than for text. *Verify*.
- **Map or tiles past 64 KB**: as for text.
- **Mosaic**: later; the vertical case for affine backgrounds may hold the reference point
  rather than remap `y` (*verify*).

### Order of work

1. **The decoding and address arithmetic**, pure, with unit tests. **Done**
   (`ppu/affine_tiles.rs`: `AffineBackground::new`, `map_position` (wrap by mask, or
   `None` outside), `tile_pixel`, `palette_entry`; the base fields shared with
   `text.rs` as `character_base` / `screen_base`). Not called yet: its dead-code warnings
   go with step 2.
2. **BG2 in mode 2 drawing**, through `Hardware`: the identity showing the map as laid out,
   each size, wrapping against transparent at every edge and for negative positions, the
   scroll registers ignored, rotation and scaling.
3. **BG3 beside it, and mode 1's mix**: BG3 by its own affine registers, priority between an
   affine and a text background; the equivalence test writing BG3's affine registers and
   mode 2 at random.

Steps 2 and 3: **done** together. `Ppu::affine_tile_pixel` (`affine_tiles.rs`) reads the map
byte and the tile byte the affine line leads to, and the palette entry; `Stretch` holds BG3's
affine line beside BG2's and both decoded `AffineBackground`s; `drawn_backgrounds` now covers
every mode (mode 1: BG0–BG1 text and BG2 affine; mode 2: BG2–BG3 affine). Tests through
`Hardware`, both renderings, whole screens against pictures worked out in the tests (each map
position its own tile, each tile pixel its own colour): the identity showing the 128 × 128
map and transparent past it, wraparound repeating it, size 1 covering the screen and size 3
ending at 1024, a negative reference point wrapping, the scroll registers ignored, steps of
2.0 shrinking the map, BG3 by its own `BG3CNT` and affine registers (not wrapping while BG2
does, so BG2's settings would show) alone and in front of or behind BG2, and mode 1's affine
BG2 over and under text BG0. The equivalence test writes every mode 0–5 and BG3's affine
registers too. A deliberate break drawing BG3 from `BG2CNT` first passed (both wrapped, same
map); the BG3 test was made to tell them apart.

## Windows

Values from GBATEK ("LCD I/O Window Feature").

### What they do

Up to **four regions**, each pixel in exactly one, chosen by position alone in this order:
**window 0** (a rectangle), **window 1** (a rectangle), **the OBJ window** (the opaque pixels
of every sprite in "OBJ window" mode; possibly scattered, one region all the same),
**outside** (every other pixel). Window 0, 1 and the OBJ window are enabled by `DISPCNT` bits
13, 14, 15; "if any of these regions is enabled then the 'Outside of Windows' region is
automatically enabled, too". None enabled: no regions, no mask.

Each region has a **control**: bits 0–4 allow BG0–BG3 and OBJ there, bit 5 allows colour
effects. `WININ` holds window 0's (bits 0–5) and window 1's (8–13); `WINOUT` outside's (0–5)
and the OBJ window's (8–13). "A layer is displayed only if both DISPCNT and WININ/OUT enable
bits are set." The backdrop always shows.

Rectangles: `WINnH` is X1 (left, bits 8–15) and X2 (right + 1, bits 0–7), `WINnV` Y1 and Y2
likewise. "Garbage values of X2>240 or X1>X2 are interpreted as X2=240", and of Y2>160 or
Y1>Y2 as Y2=160.

### How it fits

**Per pixel, two outputs: which layers may enter the candidates, and whether effects may
apply.** Windows aren't layers and have no priority: a hidden layer's candidate is simply
absent (`color: None`), as if transparent there, so the layer behind shows and `top_two`
picks among what's left. The backgrounds' order is still sorted once a stretch (windows don't
change priorities); `sort_backgrounds` and `top_two` are unchanged.

- **`ppu/window.rs`**, pure: `Windows::new` decodes `DISPCNT`'s window enables, the four
  rectangle registers and `WININ` / `WINOUT`; `at(x, y, in_obj_window)` gives a
  `WindowControl { layers, effects }`. Unit tested.
- **The renderer**: `Stretch` holds the decoded `Windows`; per pixel, a background the
  window hides is skipped. The effects flag waits for blending.
- **The sprite stage's output, fixed now**: per pixel, the OBJ candidate *and* an "in OBJ
  window" bit, the input `at` needs. Until sprites exist, the bit is false.

**Done**: `window.rs` (`Windows`, `WindowControl`), and the renderer skipping hidden
backgrounds per pixel. Unit tests: no window, inside and outside window 0, the edges (start
inside, end outside), window 0 over 1 over the OBJ window over outside, disabled windows and
the OBJ window bit ignored when it's off, the out-of-range ends, an empty rectangle, the
controls' layout (bit 5 effects, not the backdrop). Through `Hardware`, both renderings, two
flat text backgrounds so a colour says which layer got through: hiding the front layer shows
the one behind, hiding all shows the backdrop, no window enabled hides nothing, `DISPCNT` and
the window must both allow, window 0 over window 1. The equivalence test writes the window
enables and all six window registers at random. The effects flag is decoded and unused until
blending.

### Open

- **X1 > X2**: GBATEK says X2 = 240; hardware may wrap instead (inside where x ≥ X1 or
  x < X2). Following GBATEK; *verify*. Likewise Y.
- **Vertical edges by line events**: hardware may set and clear an "inside" flag when the
  line counter equals Y1 and Y2, rather than compare each line; a mid-frame `WINnV` write
  would then differ from `Y1 <= y < Y2`. Comparing for now; *verify*.

## Mosaic

Values from GBATEK ("LCD I/O Mosaic Function"). **Done**, for every layer.

- **Per layer, on or off**: `BGnCNT` bit 6, a sprite's attribute 0 bit 12. **Block sizes
  shared**: `MOSAIC` holds one for all backgrounds (bits 0–3 wide, 4–7 high) and one for all
  sprites (8–11, 12–15), each stored minus 1 (`ppu/mosaic.rs`: `Mosaic`, `Block`).
- **Blocks are aligned to the screen**, each the colour of its top-left pixel: "pixels 0-5 of
  each display row are colorized as pixel 0, pixels 6-11 as pixel 6". It changes what a layer
  samples, before compositing: windows, priority and effects see the blocky layer as is.
- **Text backgrounds**: the block's top-left screen pixel, then scrolled and looked up as
  usual (`background_pixel` swaps the coordinates).
- **Affine and bitmap backgrounds**: sampled at the block's left column on the block's first
  line's affine line, its origin taken back from the current line by `(PB, PD)` per line into
  the block (`LcdRegisters::affine_line_back`). *Verify*: hardware may latch that line's
  origin instead; they differ only if the affine registers change within a block.
- **Sprites**: each pixel of a mosaic sprite shows the sprite at its block's top-left screen
  pixel; where that's outside the sprite's box (a block starting left of or above it), it's
  transparent (*verify*: GBATEK's hint about "upper/left rows/columns of OBJ" taken
  literally; hardware may differ).
- *Verify* too: a mid-frame `MOSAIC` change (hardware counts vertical blocks with a line
  counter, so may differ from `y - y % height`).

Tests: the register and the blocks on plain values; through `Hardware`, both renderings: a
bitmap in blocks (and unchanged without its bit), an affine line advancing two rows a line in
blocks with a scroll, a scrolled text background in screen blocks, a sprite in screen blocks
with its left edge transparent (and one without the bit unchanged). The equivalence test
writes `MOSAIC` at random (`BGnCNT` and OAM already carry the bits).

## Colour effects, forced blank, green swap

**Done**. Values from GBATEK ("LCD I/O Color Special Effects", "LCD I/O Display Control").

### Colour effects (`ppu/effects.rs`)

- **Per layer, who takes part** (`BLDCNT`): 1st targets in bits 0–5 and 2nd targets in 8–13,
  each BG0–BG3, OBJ, backdrop: `Layer`'s bit order, so `Layers` straight from the register.
- **Global, what**: the effect (bits 6–7: none, alpha, brighten, darken) and its strength,
  EVA / EVB (`BLDALPHA`) and EVY (`BLDY`), sixteenths, 17 and up as 16.
- **Per pixel, whether**, from `top_two`'s pair after windows and priority: alpha only if the
  top is a 1st target and the pixel right under it a 2nd ("if so - and only if so");
  brightness if the top is a 1st target; nothing where the window's effects bit is off.
- **Semi-transparent sprites**: a top pixel from a semi-transparent sprite over a 2nd target
  always blends, "regardless of BLDCNT", and then "the brightness effect will not take
  place"; over anything else, the normal rules. The sprite buffer's flag counts only when
  the top pixel is the sprite's.
- **Arithmetic**, per 5-bit channel: alpha `min(31, (a·EVA + b·EVB) / 16)`, brighten
  `c + (31 - c)·EVY / 16`, darken `c - c·EVY / 16`, rounded down (*verify*).
- *Verify*: whether a semi-transparent sprite still blends where its window disables
  effects (here: no).

### Forced blank and green swap (`render.rs`)

- **Forced blank** (`DISPCNT` bit 7): "display white lines": every pixel drawn while it's on
  is white. The BIOS leaves it on, so a program sees white until it clears it. *Verify*:
  GBATEK's "the display begins from the beginning, following the display of two vertical
  lines" on leaving it mid-frame; not modelled.
- **Green swap** (`0x002` bit 0): "each pixel group is output as BgRbGr": each pair (even x,
  odd x) exchanges its green, "applied to the final picture". Done as each pair's odd pixel
  is drawn, so both drivers agree.

### VRAM byte writes in the bitmap modes

The bitmap modes' frames take OBJ VRAM's first 16 KB, so there background VRAM runs to
`0x14000`: a byte write below that lands in both bytes of its halfword, past it is ignored
(`VideoMemory::write`'s `bitmap_mode`). Was the `VRAM_OBJ_START` TODO.

### Tests

The registers, the arithmetic and every rule on plain values; through `Hardware`, both
renderings: alpha blending, brightening, a window without effects, semi-transparent sprites
blending (and winning over brightening), a semi-transparent sprite behind a background
changing nothing (added after a deliberate break passed), forced blank white, green swap; a
VRAM byte write in mode 3. The equivalence test writes `BLDCNT`, `BLDALPHA`, `BLDY`, green
swap and forced blank at random.

## The sprite stage

How the OBJ line buffer gets filled: which sprites, in what order, at what cost, and which
sprite's pixel wins where they overlap. Kept apart from the compositor: sprite against sprite
is its own rule, and the hardware does it apart too, a line ahead.

### When: a line ahead

- **During line N, the sprite unit draws the sprites for line N+1** into the line buffer,
  walking OAM and reading tile data from VRAM. When line N+1 is shown, the compositor reads the
  buffer.
- **The budget is cycles per line**, set by `DISPCNT` bit 5:
  - **clear: 1210 cycles**, most of the line, HBlank included (OAM busy then);
  - **set ("H-Blank Interval Free"): 954 cycles**, done before HBlank (cycle 960), so OAM is
    free for the program during HBlank, at the cost of fewer sprites per line.
- **Only for lines that will be shown**, as far as known (*verify*): the buffer is filled during
  lines 227 and 0–158, for lines 0–159. During VBlank (160–226) there's nothing to prepare,
  which fits games updating OAM freely then. Line 0's sprites are drawn during line 227.

**In the emulator**, the buffer for line N+1 is drawn where the hardware finishes:

- **bit 5 clear: at line N's end** (`LineEnd`);
- **bit 5 set: at line N's HBlank start** (`HBlankStart`), after the rest of line N is drawn
  and before the HBlank DMA;
- **only when N+1 is a visible line** (N in 227, 0–158).

This gets the case that matters right: a game setting bit 5 and rewriting OAM in HBlank (by DMA
or an interrupt) writes *after* line N+1's sprites are drawn, so its changes show on line N+2,
as on hardware. And line 0 is drawn at the end of line 227, from OAM with every VBlank update
in.

Not modelled: the hardware reads OAM progressively across line N, so a write landing mid-line
could catch some of line N+1's sprites and not others. Obscure; reading OAM all at once is the
usual model (test-ROM territory, "Which state is read when"). Drawing the buffer is an event-time
action, not a per-pixel one, so both drivers do it identically and their equivalence test isn't
affected.

### Cost: what GBATEK's per-line limit tells us

GBATEK, its notes on OBJ rendering cycles (section to cite when re-read):

> The maximum number of OBJs per line is also affected by undisplayed (offscreen) OBJs which are
> having higher priority than displayed OBJs.
>
> To avoid this, move displayed OBJs to the begin of OAM memory (ie. OBJ0 has highest priority,
> OBJ127 lowest).
>
> Otherwise (in case that the program logic expects OBJs at fixed positions in OAM) at least
> take care to set the OBJ size of undisplayed OBJs to 8x8 with Rotation/Scaling disabled (this
> reduces the overload).
>
> Does the above also apply for VERTICALLY OFFSCREEN (or VERTICALLY not on CURRENT LINE) sprites ?

What it pins down:

- **OAM is walked in index order, and the budget is spent in that order.** "Priority" here is
  the walk order, not OAM's priority bits: late entries are the ones dropped when the budget
  runs out.
- **A sprite costs its size, not its visible pixels.** Off-screen sprites still use the budget,
  and shrinking them to 8×8 with affine off helps: the cost comes from the sprite's width
  (about twice the width plus 10 for affine, from memory, *verify* the exact figures), whatever
  lands on screen. So the hardware runs across the full width and clips as it writes; clipping
  saves no time.
- **"Undisplayed" means parked off screen**, the way games often hide sprites, not the OAM
  disable bit. Whether a disabled sprite costs anything isn't said (*verify*; probably not: the
  disable bit is the proper way to hide one).

What it leaves open, by its own question: **whether a sprite not covering the line costs
anything.** Deciding "is this sprite on line N+1?" takes some time per OAM entry, so there may
be a small fixed cost per entry, or none. Test ROMs.

### The four steps

For line N+1:

1. **Walk** OAM in index order, 0 to 127.
2. **Select**: skip disabled sprites, and sprites not covering line N+1. For now these cost
   nothing: that's the open question above, so it lives in one named place.
3. **Charge** the sprite's cost from its **size** (width; about twice the width plus 10 for
   affine; double-size affine sprites count their doubled width), **before any clipping**. Stop
   when the budget (1210 or 954) runs out: the rest of OAM isn't drawn on that line.
4. **Draw** its pixels into the line buffer, clipped to the screen, by the sprite-against-sprite
   rule below.

**Steps 3 and 4 stay separate**: that's the point of GBATEK's passage. Charging only for drawn
pixels would let too many sprites through when games park them at x = 240.

### Sprite against sprite: the lowest OAM index wins

Where opaque sprite pixels overlap on the line, **the lowest OAM index wins, whatever its
priority**. Its colour, priority and flags are the OBJ layer's there. Walking OAM in index
order, that's "write only where the buffer is still transparent". GBATEK says it twice:

- "LCD OBJ - OAM Attributes", "Priority": "OBJ0 is always having priority above OBJ1-127, so
  assigning a lower BG Priority to OBJ0 than for OBJ1-127 would be a bad idea", with OBJ 0 at
  priority 1 over OBJ 1 at priority 0 as its example that "would cause garbage to be displayed".
- "DS OBJ Priority": "The GBA has been assigning OBJ priority in respect to the 7bit OAM entry
  number, regardless of the OBJs 2bit BG-priority attribute (which allowed to specify invalid
  priority orders). That problem has been fixed in DS mode".

**The "hole"** follows from that plus the compositor seeing one OBJ pixel. Sprite 0 at priority
3 overlaps sprite 1 at priority 0, over a priority-1 background: sprite 0 takes the overlap in
this stage, then loses to the background in the compositor. The background shows through
sprite 1 in sprite 0's shape, and sprite 0 isn't seen either. GBATEK only calls this "garbage";
the shape is worked out from the two rules, not quoted.

**Open, *verify* with a test ROM**: that a transparent pixel of a lower-index sprite doesn't
claim the slot (so a higher-index sprite shows through it). Expected, since otherwise every
sprite's bounding box would hide what's under it, but GBATEK doesn't say. The rule is **one
function** in this stage (with its tests), so a correction touches nothing in the compositor.

What goes in the buffer per pixel: the colour (or transparent), the winner's priority, and its
flags (semi-transparent, for the compositor's blending). Window sprites don't draw: they go into
a separate per-line mask, the OBJ window.

### Testing

All on made-up OAM and tile data, no `Hardware`:

- the walk order: overlapping sprites at indices 0 and 1, index 0 winning both when its
  priority is better and when it's worse; a transparent pixel of sprite 0 letting sprite 1
  through (*verify*);
- the hole, through the compositor: the case above (sprite 0 at priority 3 over sprite 1 at
  priority 0, a priority-1 background) shows the background in the overlap and sprite 1 around
  it;
- the budget: a parked off-screen 64×64 sprite at index 0 using the budget up so a visible
  sprite at index 50 isn't drawn; the same parked sprite at 8×8 leaving room; bit 5's smaller
  budget dropping a sprite the larger one fits;
- clipping doesn't refund: a sprite half off screen costs its full width;
- a disabled sprite and a sprite not on the line cost nothing (the current choice, *verify*);
- timing, through `Hardware`: with bit 5 set, an OAM write during line N's HBlank shows on line
  N+2, not N+1; VBlank OAM writes all show on line 0.

### OAM entries (GBATEK, "LCD OBJ - OAM Attributes")

128 entries of three attributes, 8 bytes apart (the fourth halfword of each belongs to the
affine parameters).

| Attribute | Bits | Field |
|---|---|---|
| 0 | 0–7 | Y (0–255) |
| | 8 | affine |
| | 9 | affine: double size; otherwise: disabled |
| | 10–11 | mode: normal, semi-transparent, OBJ window, prohibited |
| | 12 | mosaic |
| | 13 | colours: 16 × 16 palettes, or 256 |
| | 14–15 | shape: square, wide, tall, prohibited |
| 1 | 0–8 | X (0–511; 256 and up are negative, -256..-1) |
| | 9–13 | affine: parameter group (0–31) |
| | 12, 13 | otherwise: horizontal, vertical flip |
| | 14–15 | size: with the shape, 8 × 8 up to 64 × 64 |
| 2 | 0–9 | tile number |
| | 10–11 | priority |
| | 12–15 | palette (16 colours) |

**Which lines a sprite covers**: from Y down its height (doubled for double size). Y counts to
255 and a sprite reaching past 256 is treated as starting above the screen: "A very large OBJ
... located at Y>128 will be treated as at Y>-128, the OBJ is then displayed parts offscreen
at the TOP of the display, it is then NOT displayed at the bottom."

**Its cost**: its width `n` (doubled for double size) cycles, or `10 + 2n` if affine ("OBJ
rendering cycles"); the budget is 1210 a line, or 954 with `DISPCNT` bit 5.

### Order of work, for the sprite stage

1. **OAM decoding and the line's queue**, pure: `Sprite::new` from the three attributes (the
   fields above, the size table, X's sign, double size, the bounds), whether a sprite covers
   a line, its cost; and the queue: OAM walked in index order, sprites not shown or not on the
   line skipped at no cost (*verify*), the rest charged until the budget runs out. *Verify*:
   a sprite whose cost no longer fits isn't drawn at all here (hardware may draw part of
   it), and nothing after it is. **Done** (`ppu/sprite.rs`: `Sprite::new`, `shown`, `bounds`,
   `covers_line`, `cost`; `line_budget`, `line_sprites` giving a `LineSprites` of OAM
   indices). The prohibited shape isn't displayed and the prohibited mode is drawn as normal,
   both *verify*. Not called yet: its dead-code warnings go once the stage is wired in.
2. **Drawing a line's regular sprites** into the line buffer: tiles (OBJ VRAM from 64 KB,
   one- or two-dimensional mapping by `DISPCNT` bit 6, 16 or 256 colours, the OBJ palette),
   flips, the lowest index winning between opaque pixels, per pixel the colour, priority,
   semi-transparency, and the OBJ window bit.
3. **Affine sprites**: the parameter groups in OAM's fourth halfwords, the mapping from the
   sprite's centre, double size.
4. **Wiring**: the line-ahead timing (drawn at `LineEnd`, or `HBlankStart` with bit 5), the
   OBJ candidate into the compositor, the OBJ window into `Windows::at`; bitmap modes'
   tiles 0–511 not displayed.
5. **Sprite mosaic**: done ("Mosaic", above).

Steps 2 and 4: **done** together. `Ppu::draw_sprite_line` (`sprite.rs`) reads OAM, queues the line,
and draws each regular sprite's row into the `SpriteLine` buffer: per pixel an `ObjPixel`
(the OBJ palette entry, not a colour, so the palette is read at the pixel's time as for
backgrounds; the priority; semi-transparency; the OBJ window bit). `Sprite::pixel_at` gives a
sprite pixel's tile byte in either mapping. `LineEnd` draws the new line's buffer, or
`HBlankStart` the next line's with bit 5 (visible lines only; line 0's during line 227). The
compositor takes the buffer's pixel as the OBJ candidate, if OBJ is shown and the window
allows it, and its window bit (with OBJ shown) as `Windows::at`'s input. Tests through
`Hardware`, both renderings, whole screens: a sprite where it is, the four flips, a 16 × 16
sprite in both mappings, 256 colours, priority against a background, the lower index winning
and the "hole", the OBJ window, OBJ hidden (no OBJ window either), the line-ahead timing with
and without bit 5, the last pixel drawn before the next line's sprites, clipping and
wrapping, disabled sprites and the bitmap modes' tile limit. The equivalence test writes OAM
and `DISPCNT`'s OBJ bits at random. Two tests were strengthened after deliberate breaks
passed: the mapping test's tile colours (two tiles shared one), and the pixel-239 test
(added).

Step 3: **done**. An affine sprite's box pixel `(ix, iy)` samples sprite pixel
`tx = (PA·dx + PB·dy) >> 8 + w/2`, `ty = (PC·dx + PD·dy) >> 8 + h/2`, with `dx = ix - bw/2`,
`dy = iy - bh/2` about the box's centre (`bw × bh`, twice the size for double size; GBATEK:
"The OBJ Rotation Center is ... in the middle of the object"); outside the sprite,
transparent; no flips. The parameters: group `g`'s PA–PD in OAM entries `4g`–`4g + 3`, their
fourth halfwords, read once a sprite (`sprite.rs`: `affine_source`, pure; `Sampling` in
`draw_sprite_line`). *Verify*: the centre convention's rounding (a mirror by PA = -1 leaves
the box's column 0 transparent: it samples x = 8). Tests: the identity, double size centring
the sprite, a 2× zoom, a quarter turn, a mirror, on plain values; through `Hardware`, an
identity affine sprite drawn like a regular one, double size, a quarter turn through group 3
(group 0 all zeros, so the wrong group would show).

### Order of work, for rendering

1. **The compositor's ordering**, pure functions with their unit tests. Done: `Layer` /
   `Layers`, the backgrounds' sort (tested against a sort-free reference on all 4096
   combinations of enables and priorities) and `top_two` (`Candidate` in, `Opaque` out, the
   second `None` only under the backdrop; tested against the sort-everything reference on all
   165,888 combinations of background state, priority and OBJ pixel). Windows and effects
   were left out on purpose: see step 3.
2. **The PPU holding the frame**, the drivers (per pixel, catch-up), the `HBlankStart` hook
   (draw, then the HBlank DMA), with only the backdrop drawn: the equivalence tests start
   passing on a plain colour. Done: video memory moved into the PPU (above), so the
   backdrop colour (palette entry 0) and every write to it are the PPU's; the PPU holds the
   frame being drawn; both drivers (per pixel, catch-up) and the video-write sync point are
   done, drawing the backdrop through `top_two` (`sort_backgrounds` joins with the first
   layer: with none, there's nothing to sort), the four combinations agreeing; `Gba::frame()`
   hands out the one buffer (no swap, above). **Done.**
3. **The layers**, one at a time, each with its own tests, the equivalence tests growing as
   they arrive. **Soon after the first layer, the window mask and the effects** (blending,
   brightness, the semi-transparent OBJ rule), each its own step: until a layer exists there's
   nothing to hide or blend, and how their inputs (`WININ` / `WINOUT`, `BLDCNT`'s targets,
   `BLDALPHA`, `BLDY`) reach the compositor is best shaped by the driver that reads them per
   stretch. The arithmetic still gets its own unit tests, as listed in "Equivalence testing,
   for free". **Mosaic** comes with each layer it applies to, since it changes what a layer
   draws, not how layers combine.
   - **Mode 3: done** (`ppu/bitmap.rs`), first at the identity mapping, then through BG2's
     affine mapping (below). Bitmap modes first, as the simplest layer: BG2 reads the colour
     of the bitmap pixel it maps to straight from VRAM, `2 (240 y + x)` (transparent only
     outside the bitmap).
     `draw` now reads, once per stretch, `DISPCNT`'s mode (bits 0–2) and enables (bits 8–12,
     as `Layers`) and each `BGnCNT`'s priority, sorts the enabled backgrounds and builds
     their candidates per pixel. A background is only a candidate if its mode draws it so
     far (`drawn_backgrounds`: mode 3's BG2 alone); the others are left out as if hidden.
     Tested by hand (each VRAM colour on its own pixel, bit 15 ignored, BG2 hidden or not in
     mode 3 showing the backdrop, a mid-line `DISPCNT` write splitting the line, a mid-line
     VRAM write reaching only pixels ahead), and the four-way equivalence test now writes the
     bitmap, `DISPCNT` and `BG2CNT` at random as well as the backdrop.
   - **BG2's affine mapping: done** (`ppu/affine.rs`, `registers.rs`). GBATEK ("LCD I/O BG
     Rotation/Scaling"): "Bitmaps are implemented as BG2, with Rotation/Scaling support".
     - **The maths** (`affine.rs`, pure): `PA`–`PD` are signed 8.8, `BGnX` / `BGnY` signed
       28-bit with 8 fractional bits (the high half's top 4 bits ignored). Screen pixel `x`
       of a line shows background pixel `(origin x + PA·x, origin y + PC·x)`, rounded down
       (an arithmetic shift, so -0.5 is -1). Mode 3 makes anything outside its 240 × 160
       transparent ("the outside of the Bitmaps is always transparent").
     - **The internal reference points** (`LcdRegisters`, BG2's and BG3's): a write to
       either half of `BGnX` or `BGnY` copies that coordinate, whole, at once (the origin of
       the current line from then on; the other coordinate keeps its advanced value);
       `LineEnd` adds `PB` / `PD` after each visible line and reloads all four from their
       registers at VBlank start. *Verify*: copying the whole register on a half write; and
       whether hardware advances at the line's end or at HBlank start (only a `PB` / `PD`
       write during HBlank could tell).
     - **Power-on is all zeros** (`PA` = `PD` = 0: every pixel shows bitmap pixel (0, 0));
       the BIOS sets 1.0, and so do the tests.
     - **Tests**: the fixed-point decoding and mapping on plain values (signs, the 28-bit
       edge, a 2× zoom, a mirror, rounding down); through `Hardware`, both renderings:
       scrolling with the edges transparent, a 2 × 2 zoom, a mirror and a stretch, `PB` and
       `PC` turning the picture, a reference written mid-line becoming that line's origin,
       writing X keeping the advanced Y, and VBlank reloading; the four-way equivalence test
       now also writes BG2's affine registers (halves separately) at random.
     - Not yet: BG3's points are kept but nothing draws BG3; mosaic.
   - **Not yet testable: priority.** It's read and sorted, but with one background there's
     nothing to be in front of; it gets its tests with the second layer.
   - **Modes 4 and 5: done** (`ppu/bitmap.rs`). One bitmap reader for all three modes, each
     described by a `Bitmap` (size, `Colors::Direct` or `Colors::Paletted`, one frame or
     two), all through BG2's affine line. GBATEK ("LCD VRAM Bitmap BG Modes"):
     - **Mode 4**: 240 × 160, a byte per pixel indexing the 256-colour background palette;
       "Color 0 (backdrop) is transparent". Two frames.
     - **Mode 5**: mode 3 "cut down to 160x128"; outside it, transparent. Two frames.
     - **The frame select**, `DISPCNT` bit 4: frame 1 at VRAM `0xA000` in modes 4 and 5;
       mode 3 has one frame and ignores it.
     - **Tests**: one table test, every pixel of every mode with the frame select off and on
       (expected pictures written out from GBATEK's layouts, not from `bitmap.rs`'s table),
       then mode 5 scrolled; the equivalence test now
       writes modes 0 and 3–5, the frame select and any background palette colour at random.
       **Index 0's transparency is tested on the layer directly** (`bitmap_pixel` gives
       `None`): on screen it can't be told apart yet, since with BG2 the only layer the
       backdrop behind it is palette entry 0 itself (a deliberate break making index 0
       opaque passed every frame test). It shows once something can be behind BG2.
     - **Byte writes to VRAM from `0x10000` to `0x13FFF`** in the bitmap modes: background
       (frame 1's end), doubled like the rest; done ("Colour effects, forced blank, green
       swap", below).
   - **The text backgrounds: done** ("Text backgrounds", above).
   - **The affine tiled backgrounds: done** ("Affine tiled backgrounds", above). Every mode's
     backgrounds now draw.
   - **Windows: done** ("Windows", above).
4. **The sprite stage: done**, regular and affine sprites ("The sprite stage", above).
   **Mosaic: done** for every layer ("Mosaic", above).
5. **Colour effects, forced blank, green swap: done** ("Colour effects, forced blank, green
   swap", above). **The PPU draws everything GBATEK describes.** What's left is fine detail,
   every item marked *verify* above, for test ROMs to settle: the pixel pipeline's offset,
   tile fetch timing, the sprite budget's edge cases and the sprite line buffer's exact
   timing, the window and mosaic edge cases, affine rounding, effects rounding, forced
   blank's two lines; and reading the write-only registers as open bus, with IO open bus in
   general (`bus.md`). (Planned as: the walk, the budget, the
   line-ahead timing, the sprite-against-sprite rule, with test ROMs for the open parts, then
   the OBJ window.)
