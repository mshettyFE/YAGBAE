# Test ROMs

From [jsmolka/gba-tests](https://github.com/jsmolka/gba-tests), commit `a7113b67`, MIT
licensed (`LICENSE-gba-tests`). Prebuilt binaries, unmodified (the save and PPU ROMs renamed from `save/<name>.gba`, `ppu/<name>.gba`):

| File | Source | Result register |
|---|---|---|
| `arm.gba` | `arm/arm.asm` | R12 |
| `thumb.gba` | `thumb/thumb.asm` | R7 |
| `save-none.gba` | `save/none.asm` | R12 |
| `save-sram.gba` | `save/sram.asm` | R12 |
| `save-flash64.gba` | `save/flash64.asm` | R12 |
| `save-flash128.gba` | `save/flash128.asm` | R12 |
| `ppu-hello.gba` | `ppu/hello.asm` | none: visual |
| `ppu-shades.gba` | `ppu/shades.asm` | none: visual |
| `ppu-stripes.gba` | `ppu/stripes.asm` | none: visual |

Each ROM runs its tests in order, leaves 0 (pass) or the failing test's number in its result
register, waits for VBlank, prints the result, and spins in a branch-to-self. Run by
`yagbae-core/src/gba/rom_tests.rs`.

The save ROMs declare their backup type with an ID string (`SRAM_V`, `FLASH_V`, `FLASH512_V`,
`FLASH1M_V`; none for `save-none.gba`), which the cartridge's detection picks up.

The PPU ROMs report nothing: they draw, and are checked by eye. What they should show, worked
out from their source (BGR555 converted with `c << 3 | c >> 2`):

- `hello`: "Hello world!" in white, starting at x = 72, y = 76.
- `shades`: 15 vertical bands, 16 pixels wide (two tiles each), blue rising from black on the
  left to `#0000E7` on the right; a 16th band falls just past the right edge.
- `stripes`: 8-pixel vertical stripes in two blue-greys, starting at the left with the darker
  backdrop `#5A84AD`, then `#84A5C6` (the source's comment calls `0x6290` "green"; it isn't).
