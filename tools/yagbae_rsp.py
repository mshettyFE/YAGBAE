#!/usr/bin/env python3
"""Drive `yagbae-headless` over the GDB Remote Serial Protocol.

Start the stub, switch to no-ack mode, and speak plain RSP. Run as a program with a ROM and it
is interactive: each line is a monitor command, and a line starting with `!` is a raw packet
(the text after the `!`, sent verbatim). The binary is `$YAGBAE_HEADLESS`, or `yagbae-headless` on
`PATH`.

Standard library only, run with `python3 -I` (isolated): nothing here reads the user's
environment or site packages.
"""

import os
import subprocess
import sys

ESCAPE = ord("}")
ESCAPE_MASK = 0x20
RESERVED = b"$#}*"

# The `g` block's registers, in GDB's order (`org.gnu.gdb.arm.core`); `fps` is dropped.
REGISTERS = [f"r{i}" for i in range(16)] + ["cpsr"]


class GbaError(Exception):
    """The stub refused a request (`E01`), with the message it sent."""


class Gba:
    """A `yagbae-headless` subprocess, spoken to over RSP."""

    def __init__(self, rom, *options):
        binary = os.environ.get("YAGBAE_HEADLESS", "yagbae-headless")
        self.process = subprocess.Popen(
            [binary, *options, rom],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        # How many bytes one `m` may ask for; `qSupported` announces it (default 4 KiB).
        self.packet_size = 0x1000
        self.no_ack = False
        self._negotiate()
        # The `OK` is acknowledged; acknowledgements stop after it.
        reply = self._request(b"QStartNoAckMode")
        if reply != b"OK":
            self.close()
            raise GbaError(f"the stub refused no-ack mode: {reply!r}")
        self.no_ack = True

    def _negotiate(self):
        """`qSupported`: read the stub's `PacketSize` before the first data request."""
        reply = self._request(b"qSupported")
        for feature in reply.decode(errors="replace").split(";"):
            if feature.startswith("PacketSize="):
                try:
                    self.packet_size = int(feature[len("PacketSize=") :], 16)
                except ValueError:
                    pass

    def close(self):
        if self.process.poll() is None:
            try:
                self._send(b"k")
            except (BrokenPipeError, ValueError, OSError):
                pass
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()

    # -- the requests --------------------------------------------------------

    def registers(self):
        """`r0`–`r15` and `cpsr` as a dict (the trailing `fps` is dropped)."""
        block = _checked(self._request(b"g"))
        words = [int.from_bytes(bytes.fromhex(block[i : i + 8].decode()), "little") for i in range(0, len(block), 8)]
        return dict(zip(REGISTERS, words))

    def read(self, addr, length):
        """`length` bytes at `addr` (`m`), split into `PacketSize`-sized requests."""
        out = bytearray()
        while length > 0:
            want = min(length, max(1, self.packet_size // 2))
            reply = _checked(self._request(f"m{addr & 0xFFFFFFFF:x},{want:x}".encode()))
            data = bytes.fromhex(reply.decode())
            if not data:
                break
            out += data
            addr = (addr + len(data)) & 0xFFFFFFFF
            length -= len(data)
        return bytes(out)

    def write(self, addr, data):
        """Write `data` at `addr` (`M`)."""
        return _checked(self._request(f"M{addr:x},{len(data):x}:{data.hex()}".encode()))

    def break_at(self, addr):
        """A breakpoint at `addr` (`Z0`)."""
        return _checked(self._request(f"Z0,{addr:x},4".encode()))

    def clear_break_at(self, addr):
        return _checked(self._request(f"z0,{addr:x},4".encode()))

    def watch_write(self, addr, length):
        """A write watchpoint over `addr..addr + length` (`Z2`)."""
        return _checked(self._request(f"Z2,{addr:x},{length:x}".encode()))

    def watch_read(self, addr, length):
        """A read watchpoint (`Z3`)."""
        return _checked(self._request(f"Z3,{addr:x},{length:x}".encode()))

    def watch_access(self, addr, length):
        """A read-or-write watchpoint (`Z4`)."""
        return _checked(self._request(f"Z4,{addr:x},{length:x}".encode()))

    def cont(self):
        """Continue; the stop reply, as text (`c`)."""
        return _checked(self._request(b"c")).decode()

    def step(self):
        """One instruction; the stop reply, as text (`s`)."""
        return _checked(self._request(b"s")).decode()

    def monitor(self, command):
        """A monitor command's text. A refusal is text too: GDB's `rcmd` accepts only `OK`, so
        the stub ends a refusal with `OK` rather than an `E`. (An `E` reply from another stub
        still raises `GbaError`.)"""
        self._send(b"qRcmd," + command.encode().hex().encode())
        lines = []
        while True:
            reply = self._read_frame()
            if reply == b"OK":
                return "\n".join(lines)
            elif reply.startswith(b"E"):
                raise GbaError("\n".join(lines) or reply.decode())
            elif reply.startswith(b"O"):
                lines.append(bytes.fromhex(reply[1:].decode()).decode(errors="replace").rstrip("\n"))
            else:
                raise GbaError(f"unexpected reply {reply!r}")

    # -- the wire ------------------------------------------------------------

    def _send(self, data):
        self.process.stdin.write(_encode(data))
        self.process.stdin.flush()

    def _request(self, data):
        self._send(data)
        return self._read_frame()

    def _read_frame(self):
        while True:
            if self._read_byte() == b"$":
                break
            # `+`, `-` and `0x03` are out of band.
        escaped = bytearray()
        while True:
            byte = self._read_byte()
            if byte == b"#":
                break
            escaped += byte
        digits = self._read_byte() + self._read_byte()
        try:
            checksum = int(digits, 16)
        except ValueError:
            raise GbaError(f"the checksum {digits!r} isn't hex") from None
        if sum(escaped) & 0xFF != checksum:
            raise GbaError("bad checksum")
        data = bytearray()
        at = 0
        while at < len(escaped):
            if escaped[at] == ESCAPE:
                if at + 1 >= len(escaped):
                    raise GbaError("the reply ends with a lone escape")
                data.append(escaped[at + 1] ^ ESCAPE_MASK)
                at += 2
            else:
                data.append(escaped[at])
                at += 1
        if not self.no_ack:
            self.process.stdin.write(b"+")
            self.process.stdin.flush()
        return bytes(data)

    def _read_byte(self):
        """One byte, or `EOFError` if the stub ended (`read(1)` never returns empty)."""
        byte = self.process.stdout.read(1)
        if not byte:
            raise EOFError("the stub ended")
        return byte


def _checked(reply):
    """The reply, or `GbaError` if the stub answered with an error (`E<nn>`)."""
    if reply.startswith(b"E"):
        raise GbaError(f"the stub refused the request: {reply.decode(errors='replace')}")
    return reply


def _encode(data):
    """`$<escaped>#<two hex digits>`: the checksum covers the bytes as transmitted."""
    escaped = bytearray()
    for byte in data:
        if byte in RESERVED:
            escaped += bytes([ESCAPE, byte ^ ESCAPE_MASK])
        else:
            escaped.append(byte)
    return b"$" + bytes(escaped) + b"#" + f"{sum(escaped) & 0xFF:02x}".encode()


def _interactive(gba):
    for line in sys.stdin:
        line = line.rstrip("\n")
        if not line:
            continue
        try:
            if line.startswith("!"):
                gba._send(line[1:].encode())
                try:
                    print(gba._read_frame().decode(errors="replace"))
                except EOFError:
                    return  # `k`/`D`: the stub ended, and sends no reply.
            else:
                print(gba.monitor(line))
        except EOFError:
            return
        except GbaError as error:
            print(f"error: {error}")


HELP = """\
usage: yagbae_rsp.py <rom> [options...]

Drive `yagbae-headless` over the GDB Remote Serial Protocol and speak to it interactively.

The stub is `$YAGBAE_HEADLESS`, or `yagbae-headless` on PATH; `rom` and `options` go to it (see
`yagbae-headless --help`). Each line typed here is a monitor command (`help` lists them); a line
starting with `!` sends the rest as a raw RSP packet. Ctrl-D quits.

Examples:
  yagbae_rsp.py game.gba
  > help                 list the monitor commands
  > frame 10             run ten frames
  > !?                   raw `?`: why the target last stopped
  > !g                   raw `g`: the register block
"""


def main(argv):
    if argv and argv[0] in ("-h", "--help"):
        print(HELP, end="")
        return 0
    if not argv:
        print(HELP, end="", file=sys.stderr)
        return 2
    gba = Gba(*argv)
    try:
        _interactive(gba)
    finally:
        gba.close()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
