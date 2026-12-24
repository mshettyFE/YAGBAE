# Builds blocks.gba with a bare arm-none-eabi toolchain (no devkitPro needed).
CC      := arm-none-eabi-gcc
OBJCOPY := arm-none-eabi-objcopy
CFLAGS  := -mcpu=arm7tdmi -mthumb -mthumb-interwork -O2 -std=gnu11 -ffreestanding \
           -fno-builtin -fno-tree-loop-distribute-patterns -ffunction-sections \
           -fdata-sections -Wall -Wextra
LDFLAGS := -nostdlib -T gba.ld -Wl,--gc-sections

blocks.gba: blocks.elf fix_header.py
	$(OBJCOPY) -O binary $< $@
	python3 fix_header.py $@

blocks.elf: crt0.s main.c gba.ld
	$(CC) $(CFLAGS) crt0.s main.c $(LDFLAGS) -lgcc -o $@

clean:
	rm -f blocks.elf blocks.gba

.PHONY: clean
