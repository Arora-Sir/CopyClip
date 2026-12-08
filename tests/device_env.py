"""Where hardware tests find the daemon, its data and their devices, without hard-coding anyone's network.

Order of precedence: environment variable, then the installed app's own files, then a clear error.

    COPYCLIP_DATA_DIR=C:\\path                    folder holding config.json and logs, default %LOCALAPPDATA%\\CopyClip
    COPYCLIP_DAEMON_CMD="C:\\path\\CopyClip.exe --headless"   daemon the e2e scripts start
    COPYCLIP_TEST_DEVICE_TAB=100.x.x.x:5555       address of the device named "tab"
    COPYCLIP_TEST_SCREENSHOT_DIR=C:\\path         screenshot folder
"""

from __future__ import annotations

import json
import os
import shlex

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DATA_DIR = os.environ.get("COPYCLIP_DATA_DIR") or os.path.join(os.environ.get("LOCALAPPDATA", ""), "CopyClip")
CONFIG_PATH = os.path.join(DATA_DIR, "config.json")
LOG_PATH = os.path.join(DATA_DIR, "logs", "copyclip.log")


def config() -> dict:
    try:
        with open(CONFIG_PATH, encoding="utf-8-sig") as fh:
            return json.load(fh)
    except OSError:
        return {}


def daemon_command(*extra: str) -> list[str]:
    """The daemon an e2e script starts. The default is this checkout's release build."""
    custom = os.environ.get("COPYCLIP_DAEMON_CMD")
    if custom:
        base = [a.strip('"') for a in shlex.split(custom, posix=False)]
    else:
        base = [os.path.join(ROOT, "rust", "target", "release", "CopyClip.exe"), "--headless"]
    return [*base, "--config", CONFIG_PATH, *extra]


def device_address(name: str) -> str:
    env = os.environ.get(f"COPYCLIP_TEST_DEVICE_{name.upper()}")
    if env:
        return env
    for dev in config().get("devices", []):
        if dev.get("name") == name and dev.get("device"):
            return dev["device"]
    raise SystemExit(f"No device named {name!r}: add it to {CONFIG_PATH} or set COPYCLIP_TEST_DEVICE_{name.upper()}")


def screenshot_dir() -> str:
    env = os.environ.get("COPYCLIP_TEST_SCREENSHOT_DIR")
    if env:
        return env
    return config().get("screenshot_backup_dir") or os.path.join(os.path.expanduser("~"), "Pictures", "Screenshots", "Temporary Screenshots")
