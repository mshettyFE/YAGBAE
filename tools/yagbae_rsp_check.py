#!/usr/bin/env python3
"""Regression checks for `tools/yagbae_rsp.py`: fake stubs and the real stub, no GDB.

  escape    the framing round trip with `$ # } *`, against a spec-authored fake stub.
  refusal   a refused `qRcmd`'s `GbaError` message, against a spec-authored fake stub.
  read      `Gba.read` chunking and the 32-bit wrap, against the real stub.
  cli       the interactive front end (`help`, a `!` raw packet, a refusal, the usage path).

Requires a built `yagbae-headless` (`cargo build -p yagbae-headless`, or point `YAGBAE_HEADLESS` at one).
Standard library only; run with `python3 -I`.

Usage:
    python3 -I tools/yagbae_rsp_check.py [escape|refusal|read|cli|all] [--seed S] [--count N]
        [--<check>-count N]

`--count` sets every check; the per-check flags override it. Exits non-zero if a check finds a
difference.
"""

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from rspcheck.runner import main  # noqa: E402  (after the path is set)

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
