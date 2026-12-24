# RSP testing

How the headless stub and its Python client (`tools/yagbae_rsp.py`) are checked, what the checking
found, and what is deliberately left out. `headless.md` describes the protocol; this is only its
verification.

A differential harness (GDB as the oracle) came first, then was pared back to regression checks
that need no GDB. The differential was the discovery apparatus; it is not carried forward.

## Status

| # | What | State |
|---|---|---|
| 1 | The client's framing (escape, checksum, no-ack) | **regression check** `escape` |
| 2 | `monitor` refusal messages | **regression check** `refusal` |
| 3 | `read` chunking and the 32-bit wrap | **regression check** `read` |
| 4 | The interactive front end (`!`, refusal, usage) | **regression check** `cli` |
| 5 | The client API on a live stub | **cargo test** `the_python_client_drives_the_stub` |
| 6 | The handshake (no-ack refused, dying mid-frame) | **cargo test** `the_python_client_checks_the_handshake` |
| 7 | GDB/LLDB wire interop | **not kept**; wire-tap below if wanted |
| 8 | The watchpoint-range panic | **fixed** (stub) |
| 9 | The `qRcmd` refusal vs GDB | **fixed** (stub) |
| 10 | The `PacketSize` bound (reads, writes, frames) | **unit tests** (`transport`, `dispatch`) |

## What the differential found

**The client** (`tools/yagbae_rsp.py`), all fixed:

- `QStartNoAckMode` was assumed to have succeeded. Its reply is now checked, and a refusal raises.
- `qSupported` was never sent and `PacketSize` never read, so `read()` could ask for more than one
  packet. `_negotiate` now reads it and `read()` chunks at half.
- An error reply (`E<nn>`) reached `bytes.fromhex` and raised `ValueError`. `_checked` maps it to
  `GbaError` now.
- `_read_frame` could spin forever on a truncated frame: the payload and checksum reads returned
  `b""` and the loop never ended. A `_read_byte` helper raises `EOFError` instead.
- `close()` could block forever; it waits with a timeout and kills now.
- A lone trailing `}` escape raised `IndexError`; it raises `GbaError` now.

**The stub** (`yagbae-headless`), both fixed:

- `dispatch::watchpoint` built `addr..=addr + length.max(1) - 1` (`dispatch.rs`). `addr + length`
  overflowed in debug, so `Z2,ffffffff,1` — any range reaching past `2**32` — panicked the process.
  `addr.saturating_add(length.max(1) - 1)` clamps at the top of the address space now.
- A refused `qRcmd` was `O<message>` then `E01` (`dispatch::error`). GDB 13.1's `rcmd` accepts only
  `OK`, so `monitor` on a refusal printed the message and then `Protocol error with Rcmd` and
  dropped the connection. A refusal now ends `OK` (`dispatch::refused`), so the message comes back
  as text; `Gba.monitor` no longer raises on it.

Also learned: GDB stays in **ack mode** for this stub, because `qSupported` does not advertise
`QStartNoAckMode+`; the Python client sends it explicitly.

## The harness now

`tools/yagbae_rsp_check.py` runs four checks — `escape`, `refusal`, `cli`, `read`; the Cargo tests run
the client against the built stub plus the fake-stub handshake. No GDB. `escape` and `refusal` use
a spec-written fake stub (`tools/rspcheck/wire.py`), so the oracle is an independent
implementation, not a restatement of the client. Together the harness is ~330 lines.

## Dropped: the GDB differential

The first harness scripted GDB and scraped its text — `maintenance packet`'s `received: "…"`,
`monitor` on stderr, `info registers`, `x/16bx` — comparing against the client over generated
packets, random monitor commands, and register/memory/step sequences. It found the bugs above, but
was brittle by construction:

- the oracle was GDB's presentation, not a contract;
- GDB's `stepi` software-single-steps and its register cache goes stale after a raw packet, so the
  state walk needed `maintenance packet s` and `flushregs` workarounds;
- `maintenance packet` drains a multi-packet reply while `_request` reads one;
- GDB runs in ack mode and the client in no-ack, so the raw streams do not match at the `+` layer;
- a slow run reads as a failure (timeouts as verdicts).

A mutation campaign (mutate `yagbae_rsp.py`, run the harness) reached ~90% detection, with every
survivor an equivalent mutant. That is the evidence the client is consistent enough to stop
probing; the differential is discovery, not regression, so it is not carried.

## Open

- To re-check GDB/LLDB interop, the version to rebuild is the **wire-tap**: a proxy between GDB and
  the stub (`target remote | python3 -I tap.py <log> -- yagbae-headless …`) that logs the raw RSP both
  ways, then replays GDB's request stream through the client and compares packet payloads byte for
  byte. It drops the text scraping and the ack/lockstep workarounds; it does not reproduce GDB's
  *semantic* interpretation, which would need a second emulator.
