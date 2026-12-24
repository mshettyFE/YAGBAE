# YAGBAE Blocks

A small falling-block puzzle written for this repository, used as the web demo's
`default.gba`. Original code, font and art, under the repository's MIT licence. No third-party
assets, and the header's logo area is left blank (the emulator's default skip-boot start
doesn't check it; a full `--boot` through the built-in BIOS works too).

It plays itself until Start is pressed. Controls: Left/Right move, Down soft drop, Up hard
drop, A/B rotate, L/R hold, Start pause.

Build (needs only `arm-none-eabi-gcc`, no devkitPro):

```sh
make            # -> blocks.gba
../../tools/publish_web.sh <hugo-root> --rom blocks.gba
```

What it exercises: mode 0 with four 4bpp backgrounds, 8x8 sprites with 1D mapping, alpha
blending (BG1 panels and a semi-transparent OBJ ghost), scrolling, palette animation, the
VBlank IRQ with BIOS `VBlankIntrWait`, and PSG channels 1 (sweep), 2 and 4.
