"""Paths and defaults shared by the checks."""

import os

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOOLS = os.path.join(ROOT, "tools")
CLIENT = os.path.join(TOOLS, "gba_rsp.py")
HEADLESS = os.environ.get("GBA_HEADLESS", os.path.join(ROOT, "target/debug/gba-headless"))
ROM = os.environ.get("GBA_ROM", os.path.join(ROOT, "gba-core/tests/roms/thumb.gba"))
OPTIONS = ("--no-bios",)

# The client chooses its binary from the environment; make sure ours is the default.
os.environ.setdefault("GBA_HEADLESS", HEADLESS)
