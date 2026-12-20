"""RSP framing, written to the spec independently of the client under test, and the fake stub.

The stub runs as `python <stub>` (the client launches `python` as its "binary"), so it must be
source text. `STUB_LIB` is its framing; `ref_frame` is the same rule again for the pure encode
check.
"""

STUB_LIB = '''
import sys
HASH = bytes([35]); DOLLAR = bytes([36]); ESCAPE = bytes([125]); MASK = 0x20; RESERVED = b"$#}*"
def read_frame(f):
    while True:
        b = f.read(1)
        if not b: sys.exit(0)
        if b == DOLLAR: break
    raw = b""
    while True:
        b = f.read(1)
        if b == HASH: break
        raw += b
    f.read(2)
    out = b""; i = 0
    while i < len(raw):
        if raw[i:i+1] == ESCAPE:
            out += bytes([raw[i+1] ^ MASK]); i += 2
        else:
            out += raw[i:i+1]; i += 1
    return out
def frame(data):
    esc = b""
    for byte in data:
        esc += (ESCAPE + bytes([byte ^ MASK])) if bytes([byte]) in RESERVED else bytes([byte])
    return DOLLAR + esc + HASH + (b"%02x" % (sum(esc) & 0xff))
'''

# Echoes each request's payload straight back, so `_encode` and `_read_frame` are both
# exercised on `$`, `#`, `}` and `*`.
ECHO_STUB = STUB_LIB + '''
while True:
    packet = read_frame(sys.stdin.buffer)
    if packet in (b"k", b"D"):
        sys.exit(0)
    if packet == b"qSupported":
        sys.stdout.buffer.write(frame(b"PacketSize=1000"))
    elif packet == b"QStartNoAckMode":
        sys.stdout.buffer.write(frame(b"OK"))
    else:
        sys.stdout.buffer.write(frame(packet))
    sys.stdout.buffer.flush()
'''


def ref_frame(data):
    """The spec's framing."""
    escaped = bytearray()
    for byte in data:
        if bytes([byte]) in b"$#}*":
            escaped += bytes([0x7D, byte ^ 0x20])
        else:
            escaped.append(byte)
    return b"$" + bytes(escaped) + b"#" + (b"%02x" % (sum(escaped) & 0xFF))
