"""Paths and defaults shared by the checks."""

import os

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOOLS = os.path.join(ROOT, "tools")
CLIENT = os.path.join(TOOLS, "yagbae_rsp.py")
HEADLESS = os.environ.get("YAGBAE_HEADLESS", os.path.join(ROOT, "target/debug/yagbae-headless"))
ROM = os.environ.get("YAGBAE_ROM", os.path.join(ROOT, "yagbae-core/tests/roms/thumb.gba"))
OPTIONS = ("--no-bios",)

# The client chooses its binary from the environment; make sure ours is the default.
os.environ.setdefault("YAGBAE_HEADLESS", HEADLESS)
