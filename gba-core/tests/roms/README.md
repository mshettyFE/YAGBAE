# Test ROMs

From [jsmolka/gba-tests](https://github.com/jsmolka/gba-tests), commit `a7113b67`, MIT
licensed (`LICENSE-gba-tests`). Prebuilt binaries, unmodified:

| File | Source | Result register |
|---|---|---|
| `arm.gba` | `arm/arm.asm` | R12 |
| `thumb.gba` | `thumb/thumb.asm` | R7 |

Each ROM runs its tests in order, leaves 0 (pass) or the failing test's number in its result
register, waits for VBlank, prints the result, and spins in a branch-to-self. Run by
`gba-core/src/gba/rom_tests.rs`.
