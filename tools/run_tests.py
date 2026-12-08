"""Entry point for the Python test tiers. The Rust tiers run with `cargo test --workspace` in `rust/`.

    python tools/run_tests.py                                       # tests of the repository tools
    python tools/run_tests.py --blackbox "<full path to copyclip.exe>"   # drive a built daemon from outside
    python tools/run_tests.py --device tests/test_e2e.py            # hardware script, explicit opt-in

Tiers
    unit     tests/unit/*. Safe anywhere, any time.
    blackbox tests/blackbox/*. Starts the given daemon command with --headless --no-clipboard
             --instance blackbox and a temp config, then drives it only through its control API,
             its push port and fake TCP devices. Safe beside the installed app: its own mutex,
             ports, state and logs, and it never touches the Windows clipboard or a real device.
    device   Hardware scripts. Need COPYCLIP_DEVICE_TESTS=1 and an explicit script path.
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TESTS = os.path.join(ROOT, "tests")


def run_script(name_or_path: str) -> bool:
    path = name_or_path if os.path.isabs(name_or_path) else os.path.join(ROOT, name_or_path)
    if not os.path.isfile(path):
        path = os.path.join(TESTS, os.path.basename(name_or_path))
    print(f"\n=== {os.path.relpath(path, ROOT)} ===", flush=True)
    return subprocess.run([sys.executable, path], cwd=ROOT).returncode == 0


def run_unit() -> bool:
    sys.path.insert(0, ROOT)
    suite = unittest.defaultTestLoader.discover(os.path.join(TESTS, "unit"), top_level_dir=ROOT)
    result = unittest.TextTestRunner(verbosity=1).run(suite)
    return result.wasSuccessful()


def run_blackbox(command: str) -> bool:
    sys.path.insert(0, ROOT)
    os.environ["COPYCLIP_BLACKBOX_CMD"] = command
    suite = unittest.defaultTestLoader.discover(os.path.join(TESTS, "blackbox"), top_level_dir=ROOT)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    from tests.blackbox import harness
    if harness._TARGET is not None:
        harness._TARGET.stop()
    return result.wasSuccessful()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--device", nargs="+", metavar="SCRIPT", help="run hardware scripts")
    ap.add_argument("--blackbox", metavar="COMMAND", help="run the black-box tier against a daemon command")
    args = ap.parse_args()

    if args.device:
        if os.environ.get("COPYCLIP_DEVICE_TESTS") != "1":
            print("Refusing: set COPYCLIP_DEVICE_TESTS=1. These scripts write real devices.")
            return 2
        return 0 if all([run_script(s) for s in args.device]) else 1

    ok = run_blackbox(args.blackbox) if args.blackbox else run_unit()
    print("\nRESULT:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
