"""Fill in the GBA cartridge header checksum (0xBD) of a ROM in place."""
import sys

path = sys.argv[1]
with open(path, "rb") as f:
    rom = bytearray(f.read())
rom[0xBD] = (-(sum(rom[0xA0:0xBD]) + 0x19)) & 0xFF
with open(path, "wb") as f:
    f.write(rom)
