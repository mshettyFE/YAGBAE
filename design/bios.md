# BIOS

Running real BIOS code instead of a zeroed BIOS area: the boot, and the `SWI` calls games
make (`VBlankIntrWait`, `IntrWait`, `Div`, `CpuSet`, decompression, ...).

## Which BIOS

Nintendo's BIOS is copyrighted: it can't be shipped, and downloading one is infringement.
Dumping it from a console you own is legal in many places, but not everywhere. So nothing here
depends on it:

- **The test BIOS** is the [Cult-of-GBA BIOS](https://github.com/Cult-of-GBA/BIOS), an
  open-source replacement "written completely in ARM assembly from scratch", MIT licensed, by
  DenSinH and fleroviux (NanoBoyAdvance), with contributors from other emulators. Vendored in
  `yagbae-core/tests/bios/` (binary, licence, README with the commit, checksum and build command).
- **Any BIOS image** can be loaded (`Gba::with_bios`, `Gba::boot`): a user's own dump, or the
  open-source one. The emulator ships none.
- **HLE** (implementing the calls in the emulator) is a possible later fallback for running with
  no image at all. Not planned: the real code gets timing, registers and the BIOS latch right
  for free, and an HLE comparison (see "Where this BIOS differs from GBATEK") found only small
  differences — not worth the extra code.

The Cult-of-GBA BIOS's authors: "high accuracy is a non-goal. But we aim to make it compatible
with most commercial games." So tests use it for **behaviour** (the boot reaches the
cartridge, an `SWI` does what it says), never to pin values specific to Nintendo's BIOS (cycle
counts, registers left behind, the BIOS read latch). Known gaps (its README): some sound calls;
BIOS-memory reads not handled in every call.

## Starting a console

| Constructor | BIOS area | Starts at |
|---|---|---|
| `Gba::new(rom)` | zeros | the cartridge, as the BIOS leaves things (`skip_bios`) |
| `Gba::with_bios(rom, bios)` | `bios` | the cartridge, as the BIOS leaves things (`skip_bios`); `swi` runs the BIOS |
| `Gba::boot(rom, bios)` | `bios` | the reset vector (`0x0000_0000`, SVC mode, IRQs off): the BIOS boots the cartridge itself |

`with_bios` is the everyday one: real `SWI`s, no boot screen to wait through. `boot` runs the
whole power-on sequence (about a second, 63 frames with this BIOS), mostly for checking
`skip_bios`.

## `skip_bios`, checked against a real boot

`skip_bios` claims to leave the machine as the BIOS does when it jumps to the cartridge. The
boot equivalence test (`gba/bios_tests.rs`) checks that claim: boot with the BIOS to the
cartridge's first instruction, start another console with `with_bios`, and compare everything.

Running it the first time found two things `skip_bios` didn't do, now fixed:

- **LR is `0x0800_0000`**: the BIOS jumps to the cartridge with `mov lr, #0x08000000; bx lr`.
- **IO registers left non-zero** (`BIOS_BOOT_IO` in `hardware.rs`): `DISPCNT = 0x0080` (forced
  blank), backgrounds 2 and 3's affine `PA` / `PD = 0x0100` (1.0), `SOUNDCNT_H = 0x880E`,
  `SOUNDBIAS = 0x0200`, `RCNT = 0x8000`. This BIOS's own comment lists them as what the
  official BIOS leaves ("testing on my emulators gave the following non-zero values"),
  *verify* against Nintendo's.

What now matches exactly: the CPU (all registers, every bank and SPSR, CPSR, pipeline),
EWRAM, IWRAM, palette, VRAM, interrupts, timers, and the IO block apart from:

| IO | Why it differs |
|---|---|
| `DISPSTAT`, `VCOUNT` | the line the boot ended on (time differs; `skip_bios` starts at line 0) |
| `JOYCNT` (`0x140`) | `RegisterRamReset` writes 7 to acknowledge its flags; the register isn't implemented, and plain storage keeps the 7 (hardware would read 0) |
| `POSTFLG` (`0x300`) | this BIOS never sets it; Nintendo's sets it to 1 (GBATEK), which `skip_bios` follows |

`SOUND3CNT_L` (`0x070`) used to be listed here: this BIOS's `RegisterRamReset` writes `0x70`,
which plain storage kept. Now that the APU owns the sound registers, the BIOS's later
`SOUNDCNT_X` disable (bit 7 clear) resets the PSG registers (`hardware/apu.rs`), so both boots
read 0. (mGBA behaves the same way, so this BIOS's write was never observable.)

And **OAM**, because of a bug in this BIOS: its `RegisterRamReset` never clears OAM, the
highest of the flags it loops over. The loop is `lsrs r3, #1; beq return; bcc loop`: shifting
the last flag out leaves r3 at 0, so `beq` returns before `bcc` acts on the flag. The boot
screen's sprites stay in OAM. Reproduced in mGBA 0.10.5 (2026-11-28): booted with this BIOS and
stopped at `0x0800_0000` (through its GDB stub), it leaves the same 23 non-zero OAM words, value
for value, and `POSTFLG` 0 too. So it's the BIOS, not emulation. (Worth reporting upstream.)

The test asserts exactly these differences: a new one fails it, and so does a listed one that
goes away (the OAM check fails if the bug is fixed, as a reminder to update it).

Also not compared, and different: time (`cycles`), the PPU's position, and the BIOS read latch
(`skip_bios` sets the official BIOS's value; this BIOS leaves its own).

## Tests

- The boot equivalence check, above.
- The boot takes 30–120 frames (63 now), through the BIOS's `swi_Halt` VBlank waits: `HALTCNT`
  with `IME` off, the halt wake path, for real.
- `with_bios`: `swi 6` (`Div`) returns 14 r 2 for 100 / 7; `swi 2` (`Halt`) returns only after
  an enabled timer interrupt.
- `thumb.gba` passes after a real boot.

## Where this BIOS differs from GBATEK

An HLE prototype — implementing the SWIs in Rust and diffing the result against this image — was
written and then dropped: the differences it found are real but small, and none was worth the
extra code. They are recorded here as *verify against Nintendo's* items: this image is the
reference we can ship, not the authority.

- **`Div` / `DivArm` (`06h` / `07h`)**: for a negative divisor the remainder takes the
  **quotient's** sign; GBATEK, C, and mGBA take the **dividend's**. `100 / -7` leaves `r1 = -2`
  here, `+2` documented. The quotient and `|quotient|` (`r0` / `r3`) agree.
- **`GetBiosChecksum` (`0Dh`)**: returns Nintendo's documented `0xBAAE187F` as a constant rather
  than computing the running image's own word sum. Games expect the constant.
- **`SoundBias` (`19h`)**: not implemented — it leaves `SOUNDBIAS` unchanged, where GBATEK says
  it ramps to level 0 or `0x200`. (Its README lists "some sound calls" as gaps.)
- **`MidiKey2Freq` (`1Fh`)**: the fine adjustment (`fp`) is fixed-point, so an `f64`
  `key / 2^((180 - key - fp/256)/12)` matches for `fp = 0` but not otherwise (key 48, fp 128:
  `227760` here vs `227665` modelled).
- **`BgAffineSet` (`0Eh`)**: the sine table rounds `cos(135°) * 256` to `-182`; the exact value
  is `-181.02`, which a float model truncates to `-181`. A 1-LSB difference at some angles.

Everything else the prototype compared matched byte for byte: `Sqrt`, `ArcTan`, `ArcTan2`,
`CpuSet` / `CpuFastSet` (including the count rounded up to 8 words), `BitUnPack`, `LZ77`
(Wram/Vram), `HuffUnComp`, `RL` (Wram/Vram), `Diff8bit` / `Diff16bit`, and `ObjAffineSet`.
Not compared: `RegisterRamReset` (a whole-machine reset, and its OAM bug is already asserted by
the boot equivalence test), the halt family (timing), and the sound-driver / multiboot calls.

## Not yet

- The BIOS read latch after a real boot (`BusLatches`): checked against Nintendo's value only
  by `skip_bios`; this BIOS's differs by design.
- `JOYCNT` / serial: plain storage (so the acknowledge write above sticks).
