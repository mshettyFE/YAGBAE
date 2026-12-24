"""The checks' entry point: the CLI and the report.

Run `tools/yagbae_rsp_check.py` (a thin shim over this) to use it.
"""

import argparse
import random
import sys

from .checks import check_cli, check_escape, check_read, check_refusal

CHECKS = {"escape": check_escape, "refusal": check_refusal, "cli": check_cli, "read": check_read}
CHECK_TIMEOUT = 60


def report(name, failures):
    print(f"{name}: {'ok' if not failures else str(len(failures)) + ' DIFF'}")
    for failure in failures[:10]:
        print(f"  {failure.case!r}\n    expected={failure.expected!r}\n    actual={failure.actual!r}")


def main(argv):
    parser = argparse.ArgumentParser(
        prog="yagbae_rsp_check.py",
        description="Regression checks for tools/yagbae_rsp.py: " + ", ".join(f"`{name}`" for name in CHECKS) + ".",
        epilog="examples: `yagbae_rsp_check.py all`, `yagbae_rsp_check.py read --count 200`",
    )
    parser.add_argument("check", nargs="?", default="all", choices=[*CHECKS, "all"],
                        help="which check to run (default: all)")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--count", type=int, default=120, help="inputs per check")
    for name in CHECKS:
        parser.add_argument(f"--{name}-count", type=int, default=None,
                            help=f"override --count for `{name}`")
    args = parser.parse_args(argv)
    names = list(CHECKS) if args.check == "all" else [args.check]
    failed = False
    for name in names:
        count = getattr(args, f"{name}_count") or args.count
        failures = CHECKS[name](random.Random(f"{name}-{args.seed}"), count, CHECK_TIMEOUT)
        report(name, failures)
        failed = failed or bool(failures)
    return 1 if failed else 0
