"""The regression checks. No GDB, and no test double beyond a spec-written fake stub.

`escape` and `refusal` run a fake stub as the client's binary; `read` checks chunking and the
32-bit wrap against the real stub; `cli` drives the script over stdin.
"""

import os
import subprocess
import sys
import tempfile
from contextlib import contextmanager
from typing import NamedTuple

from yagbae_rsp import Gba

from .config import CLIENT, OPTIONS, ROM
from .wire import ECHO_STUB, ref_frame


class Failure(NamedTuple):
    case: object
    expected: object
    actual: object


@contextmanager
def fake_stub(source):
    """Run `source` as the client's binary, restoring `YAGBAE_HEADLESS` afterwards."""
    with tempfile.NamedTemporaryFile("w", suffix=".py", delete=False) as file:
        file.write(source)
        path = file.name
    previous = os.environ.get("YAGBAE_HEADLESS")
    os.environ["YAGBAE_HEADLESS"] = sys.executable
    try:
        yield path
    finally:
        if previous is None:
            os.environ.pop("YAGBAE_HEADLESS", None)
        else:
            os.environ["YAGBAE_HEADLESS"] = previous
        os.unlink(path)


def _close(gba):
    try:
        gba.close()
    except Exception:
        pass


def check_escape(rng, count, timeout):
    from yagbae_rsp import _encode

    payloads = [bytes(rng.randrange(256) for _ in range(rng.randrange(0, 300))) for _ in range(count)]
    # The pure `_encode` check first: no stub, so an encode bug is caught before any pipe.
    for payload in payloads:
        if _encode(payload) != ref_frame(payload):
            return [Failure(payload[:32], "the spec's frame", _encode(payload))]

    failures = []
    with fake_stub(ECHO_STUB) as stub:
        gba = Gba("ignored", stub)
        try:
            for payload in payloads:
                reply = gba._request(payload)
                if reply != payload:
                    failures.append(Failure(payload[:32], payload, reply))
                    break
        finally:
            _close(gba)
    return failures


def check_refusal(rng, count, timeout):
    """A refused command is reported as text, not an `E` reply: GDB's `rcmd` accepts only `OK`,
    and the stream must stay usable afterwards."""
    gba = Gba(ROM, *OPTIONS)
    failures = []
    try:
        message = gba.monitor("frobnicate")
        if message != "unknown command `frobnicate`":
            failures.append(Failure("refusal message", "unknown command `frobnicate`", message))
        if "commands:" not in gba.monitor("help"):
            failures.append(Failure("stream after a refusal", "usable", "desynced"))
    finally:
        _close(gba)
    return failures


def _raw_memory(gba, addr, length):
    """`length` bytes at `addr` as the stub sends them, in `PacketSize` chunks (the oracle)."""
    out = bytearray()
    while length > 0:
        want = min(length, gba.packet_size)
        out += bytes.fromhex(gba._request(b"m%x,%x" % (addr & 0xFFFFFFFF, want)).decode())
        addr = (addr + want) & 0xFFFFFFFF
        length -= want
    return bytes(out)


def check_read(rng, count, timeout):
    """`read` against one big `m`: chunk boundaries, the 32-bit wrap, and no request larger
    than half a `PacketSize`."""
    gba = Gba(ROM, *OPTIONS)
    # The negotiated size must match what the stub announces, not just be internally consistent.
    announced = int(gba._request(b"qSupported").split(b"PacketSize=")[1].split(b";")[0], 16)
    if gba.packet_size != announced:
        _close(gba)
        return [Failure("packet_size", announced, gba.packet_size)]
    failures = []
    try:
        for _ in range(count):
            base = rng.choice([0x08000000, 0x02000000, 0x03000000, 0xFFFFFFF0, 0xFFFFFF00])
            length = rng.choice([0, 1, 2, 3, 7, gba.packet_size - 1, gba.packet_size,
                                 gba.packet_size + 1, 2 * gba.packet_size + 7])
            addr = (base + rng.randrange(0, 0x40)) & 0xFFFFFFFF
            expected = _raw_memory(gba, addr, length)
            seen = []
            original = gba._request

            def spy(data, seen=seen, original=original):
                if data.startswith(b"m"):
                    seen.append(int(data.split(b",")[1], 16))
                return original(data)

            gba._request = spy
            try:
                got = gba.read(addr, length)
            finally:
                gba._request = original
            if got != expected:
                failures.append(Failure((addr, length), expected[:16].hex(), got[:16].hex()))
                break
            if any(step > max(1, gba.packet_size // 2) for step in seen):
                failures.append(Failure((addr, length), "requests at most PacketSize/2", seen))
                break
    finally:
        _close(gba)
    return failures


def check_cli(rng, count, timeout):
    """The interactive front end over real stdin: `help`, a `!` raw packet, a refusal, EOF;
    and the no-argument usage line and exit code."""
    failures = []
    try:
        proc = subprocess.run([sys.executable, "-I", CLIENT, ROM, *OPTIONS],
                              input=b"help\n!?\nfrobnicate\n\n",
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    except subprocess.TimeoutExpired:
        return [Failure("cli", "output", "the script timed out")]
    out = proc.stdout.decode(errors="replace")
    for name, needle in [("help", "commands:"), ("! raw packet", "T05"),
                         ("refusal", "unknown command `frobnicate`")]:
        if needle not in out:
            failures.append(Failure(name, needle, out[:160]))
    if proc.returncode != 0:
        failures.append(Failure("exit code", 0, proc.returncode))

    try:
        usage = subprocess.run([sys.executable, "-I", CLIENT], stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, timeout=timeout)
    except subprocess.TimeoutExpired:
        failures.append(Failure("usage", "output", "the script timed out"))
        return failures
    if usage.returncode != 2:
        failures.append(Failure("usage exit code", 2, usage.returncode))
    if b"usage:" not in usage.stderr:
        failures.append(Failure("usage text", "usage:", usage.stderr[:80]))
    return failures
