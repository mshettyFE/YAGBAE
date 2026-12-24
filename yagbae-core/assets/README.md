# Test BIOS

`cult-of-gba-bios.bin`: the [Cult-of-GBA BIOS](https://github.com/Cult-of-GBA/BIOS), an
open-source replacement for the GBA BIOS, "written completely in ARM assembly from scratch"
(no Nintendo code). MIT licensed (`LICENSE-cult-of-gba-bios`).

- Commit `61158c3ca38e5742425c65ae3d7080c02f59df57` (2026-11-15).
- Built from source, identical to the repository's own `bios.bin`:

  ```sh
  arm-none-eabi-as -I <repo> <repo>/entrypoint.s -mcpu=arm7tdmi -o entrypoint.o
  arm-none-eabi-objcopy entrypoint.o cult-of-gba-bios.bin -O binary
  ```

- SHA-256 `5b5178cb8bc10c2a95546c9a72cd59575120d2a3034e900fc772c38c48fc2dd9`, 16384 bytes.

Its authors: "high accuracy is a non-goal", so tests use it for behaviour (the boot, `SWI`s
working), never to pin values specific to Nintendo's BIOS (cycle counts, registers left behind,
the BIOS read latch). Used by `yagbae-core/src/gba/bios_tests.rs`; see `design/bios.md`.
