# Test ROMs

From [jsmolka/gba-tests](https://github.com/jsmolka/gba-tests), commit `a7113b67`, MIT
licensed (`LICENSE-gba-tests`). Prebuilt binaries, unmodified (the save ROMs renamed from `save/<name>.gba`):

| File | Source | Result register |
|---|---|---|
| `arm.gba` | `arm/arm.asm` | R12 |
| `thumb.gba` | `thumb/thumb.asm` | R7 |
| `save-none.gba` | `save/none.asm` | R12 |
| `save-sram.gba` | `save/sram.asm` | R12 |
| `save-flash64.gba` | `save/flash64.asm` | R12 |
| `save-flash128.gba` | `save/flash128.asm` | R12 |

Each ROM runs its tests in order, leaves 0 (pass) or the failing test's number in its result
register, waits for VBlank, prints the result, and spins in a branch-to-self. Run by
`gba-core/src/gba/rom_tests.rs`.

The save ROMs declare their backup type with an ID string (`SRAM_V`, `FLASH_V`, `FLASH512_V`,
`FLASH1M_V`; none for `save-none.gba`), which the cartridge's detection picks up.
