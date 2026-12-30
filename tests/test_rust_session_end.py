"""A Windows shutdown or restart must leave a clean exit behind (BUG-036).

NOTE: The instance has its own mutex name, temp config, key and state, no devices and no clipboard access.
NOTE: It shows a tray icon for a few seconds. Only its own windows get the messages Windows sends at shutdown.
NOTE: Run it with COPYCLIP_RUST_EXE set to the full path of a copyclip.exe under rust/target, which leaves the autostart entry alone.
"""

from __future__ import annotations

import ctypes
import json
import os
import shutil
import socket
import subprocess
import tempfile
import time
import unittest
import urllib.request
from ctypes import wintypes

EXE = os.environ.get("COPYCLIP_RUST_EXE", "")
WM_QUERYENDSESSION, WM_ENDSESSION, SMTO_ABORTIFHUNG = 0x0011, 0x0016, 0x0002
SHELL_WINDOW = "Tao Thread Event Target"


def windows_of(pid):
    """(handle, class name) of every top-level window the process owns, hidden ones included."""
    user32 = ctypes.windll.user32
    found = []

    def visit(hwnd, _):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(wintypes.HWND(hwnd), ctypes.byref(owner))
        if owner.value == pid:
            name = ctypes.create_unicode_buffer(128)
            user32.GetClassNameW(wintypes.HWND(hwnd), name, 128)
            found.append((hwnd, name.value))
        return True

    user32.EnumWindows(ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)(visit), 0)
    return found


def send(hwnd, message, wparam):
    function = ctypes.windll.user32.SendMessageTimeoutW
    function.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM, wintypes.UINT, wintypes.UINT, ctypes.POINTER(ctypes.c_size_t)]
    function.restype = ctypes.c_ssize_t
    result = ctypes.c_size_t()
    function(hwnd, message, wparam, 0, SMTO_ABORTIFHUNG, 5000, ctypes.byref(result))


@unittest.skipUnless(os.path.isfile(EXE) and "\\target\\" in EXE.lower(), "set COPYCLIP_RUST_EXE to a copyclip.exe built under rust/target")
class RustSessionEnd(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="cc-session-")
        self.cfg = os.path.join(self.dir, "config.json")
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        self.write("copyclip.key", "a" * 64)
        self.write("config.json", json.dumps({"devices": [], "domains": [], "key_file": "copyclip.key", "state_dir": "state", "push_port": port, "autostart": False}))
        self.proc = None

    def tearDown(self):
        if self.proc and self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(timeout=10)
        shutil.rmtree(self.dir, ignore_errors=True)

    def write(self, name, text):
        with open(os.path.join(self.dir, name), "w", encoding="utf-8") as fh:
            fh.write(text)

    def start(self):
        args = [EXE, "--worker", "--instance", "sessiontest", "--no-clipboard", "--config", self.cfg, "--logs-dir", os.path.join(self.dir, "logs")]
        self.proc = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def wait_for(self, check, what):
        end = time.time() + 40
        while time.time() < end and self.proc.poll() is None:
            if check():
                return
            time.sleep(0.2)
        self.fail(f"timed out waiting for {what}")

    def test_session_end_marks_a_clean_exit(self):
        marker = os.path.join(self.dir, "state", "running.marker")
        control = os.path.join(self.dir, "state", "control.json")
        self.start()
        self.wait_for(lambda: os.path.isfile(control) and any(name == SHELL_WINDOW for _, name in windows_of(self.proc.pid)), "the tray shell")
        time.sleep(2)
        self.assertTrue(os.path.isfile(marker), "a running instance leaves its marker")
        for message, wparam in ((WM_QUERYENDSESSION, 0), (WM_ENDSESSION, 1)):
            for hwnd, _ in windows_of(self.proc.pid):
                if self.proc.poll() is None:
                    send(hwnd, message, wparam)
        self.proc.wait(timeout=20)
        self.assertFalse(os.path.exists(marker), "the next start would report a crash")
        self.assertFalse(os.path.exists(control), "control.json names a process that is gone")


if __name__ == "__main__":
    unittest.main()
