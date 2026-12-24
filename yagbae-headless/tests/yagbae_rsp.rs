//! Drives the built stub through `tools/yagbae_rsp.py`, so the client and the stub stay in step.
//!
//! The regression checks live in `tools/yagbae_rsp_check.py` (fake stubs and the real stub, no
//! GDB); this runs the ones that need a built `yagbae-headless`, plus a self-contained handshake
//! check. The client API smoke is inline (`DRIVER`).

use std::process::{Command, Output, Stdio};

/// A broad API smoke: `qSupported`/`PacketSize`, `help`, `frame`, registers, a chunked read, a
/// breakpoint, a watchpoint, continue, a refused command, and the error reply behind it.
const DRIVER: &str = r#"
import os, sys
sys.path.insert(0, os.environ["YAGBAE_TOOLS"])
from yagbae_rsp import Gba, GbaError, _checked

gba = Gba(os.environ["YAGBAE_ROM"])
assert gba.packet_size == 0x1000, "qSupported's PacketSize is read"
assert "frame" in gba.monitor("help")
assert gba.monitor("frame 1").startswith("stop done frame=1")
assert set(gba.registers()) == {f"r{i}" for i in range(16)} | {"cpsr"}
assert len(gba.read(0x08000000, 4)) == 4
assert gba.read(0x08000000, 0) == b""
# More than one PacketSize is split into several `m` requests and stitched back together.
chunk = gba.packet_size
assert len(gba.read(0x08000000, chunk)) == chunk
assert gba.read(0x08000000, 0x40) == gba.read(0x08000000, 0x20) + gba.read(0x08000020, 0x20)
assert gba.break_at(0x08000000) == b"OK"
assert gba.clear_break_at(0x08000000) == b"OK"
assert gba.step().startswith("T05")
# A write watchpoint over everything: the game's next write stops `c`.
assert gba.watch_write(0x00000000, 0xFFFFFFFF) == b"OK"
assert gba.cont().startswith("T05watch")
# An error reply is turned into `GbaError`, not a `ValueError` from parsing "E01" as hex.
try:
    _checked(b"E01")
    raise AssertionError("an E reply must raise")
except GbaError:
    pass
# A refused command comes back as text (GDB's rcmd accepts only OK), and the stream stays good.
assert gba.monitor("frobnicate") == "unknown command `frobnicate`"
assert "banks." in gba.monitor("cpu"), "the stream is still good"
gba.close()
print("ok")
"#;

/// A stub that says no to `QStartNoAckMode`, and one that dies mid-frame: the client must
/// refuse to pretend either worked.
const HANDSHAKE: &str = r#"
import os, sys, tempfile
sys.path.insert(0, os.environ["YAGBAE_TOOLS"])
from yagbae_rsp import Gba, GbaError

REFUSES_NO_ACK = '''
import sys
HASH = bytes([35])
def read_frame(f):
    while True:
        b = f.read(1)
        if not b: sys.exit(0)
        if b == b"$": break
    esc = b""
    while True:
        b = f.read(1)
        if b == HASH: break
        esc += b
    f.read(2)
    return esc
def frame(data):
    return b"$" + data + HASH + (b"%02x" % (sum(data) & 0xff))
while True:
    packet = read_frame(sys.stdin.buffer)
    if packet == b"QStartNoAckMode":
        sys.stdout.buffer.write(frame(b"E01"))
    elif packet in (b"k", b"D"):
        sys.exit(0)
    elif packet.startswith(b"qSupported"):
        sys.stdout.buffer.write(frame(b"PacketSize=1000"))
    else:
        sys.stdout.buffer.write(frame(b"OK"))
    sys.stdout.buffer.flush()
'''

DIES_MID_FRAME = '''
import sys
sys.stdout.buffer.write(b"$")
sys.stdout.buffer.flush()
sys.exit(0)
'''

def run(script, expected):
    f = tempfile.NamedTemporaryFile("w", suffix=".py", delete=False)
    f.write(script); f.close()
    try:
        Gba("ignored", f.name)
    except expected:
        return
    else:
        raise AssertionError("a broken stub wasn't rejected")
    finally:
        os.unlink(f.name)

run(REFUSES_NO_ACK, GbaError)
run(DIES_MID_FRAME, EOFError)
print("ok")
"#;

fn python3_available() -> bool {
    Command::new("python3").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok()
}

fn run_driver(driver: &str, headless: &str) -> Output {
    Command::new("python3")
        .args(["-I", "-c", driver])
        .env("YAGBAE_TOOLS", concat!(env!("CARGO_MANIFEST_DIR"), "/../tools"))
        .env("YAGBAE_ROM", concat!(env!("CARGO_MANIFEST_DIR"), "/../yagbae-core/tests/roms/thumb.gba"))
        .env("YAGBAE_HEADLESS", headless)
        .output()
        .expect("python3 runs")
}

fn assert_ok(output: Output, what: &str) {
    assert!(
        output.status.success(),
        "{what} failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("ok"));
}

/// Run one check from `tools/yagbae_rsp_check.py` and require it to pass.
fn run_check(name: &str, count: &str) -> Output {
    Command::new("python3")
        .args(["-I", concat!(env!("CARGO_MANIFEST_DIR"), "/../tools/yagbae_rsp_check.py"), name, "--count", count])
        .env("YAGBAE_HEADLESS", env!("CARGO_BIN_EXE_yagbae-headless"))
        .env("YAGBAE_ROM", concat!(env!("CARGO_MANIFEST_DIR"), "/../yagbae-core/tests/roms/thumb.gba"))
        .output()
        .expect("python3 runs")
}

#[test]
fn the_python_client_drives_the_stub() {
    if !python3_available() {
        eprintln!("skipping: no python3");
        return;
    }
    assert_ok(run_driver(DRIVER, env!("CARGO_BIN_EXE_yagbae-headless")), "the client");
}

/// The fakes are Python scripts, so the "stub binary" is python3 itself.
#[test]
fn the_python_client_checks_the_handshake() {
    if !python3_available() {
        eprintln!("skipping: no python3");
        return;
    }
    assert_ok(run_driver(HANDSHAKE, "python3"), "the handshake checks");
}

/// The framing round trip with reserved bytes (`$`, `#`, `}`, `*`), which the real stub never
/// puts on the wire: a fake stub echoes payloads back and `_encode` is checked against the
/// spec's own framing.
#[test]
fn the_python_client_escapes_reserved_bytes() {
    if !python3_available() {
        eprintln!("skipping: no python3");
        return;
    }
    assert_ok(run_check("escape", "150"), "the escape round trip");
}

/// A refused monitor command: `GbaError`'s message must be the refusal's `O` lines, or `E01`
/// when there are none. Fake stub, so no built stub.
#[test]
fn the_python_client_reports_refusals() {
    if !python3_available() {
        eprintln!("skipping: no python3");
        return;
    }
    assert_ok(run_check("refusal", "5"), "the refusal check");
}

/// `read` split across `PacketSize` chunks, including reads that cross the 32-bit wrap, each
/// against one big `m` request.
#[test]
fn the_python_client_reads_across_packets() {
    if !python3_available() {
        eprintln!("skipping: no python3");
        return;
    }
    assert_ok(run_check("read", "80"), "the read check");
}

/// The interactive front end over real stdin: `help`, a `!` raw packet, a refusal, EOF, and
/// the no-argument usage path.
#[test]
fn the_python_client_interactive() {
    if !python3_available() {
        eprintln!("skipping: no python3");
        return;
    }
    assert_ok(run_check("cli", "1"), "the interactive check");
}
