"""System tier: global hotkeys in the Rust tray app, driven with real key events on the desktop.

Run it with the debug or release exe and the system tier switch, on a quiet desktop:

    COPYCLIP_SYSTEM_TESTS=1 COPYCLIP_RUST_EXE=rust/target/debug/copyclip.exe python tests/test_rust_hotkeys_live.py

NOTE: It starts its own isolated instance (own mutex, ports and state) with no clipboard and no devices, so a running CopyClip is not touched.
NOTE: It presses Ctrl+Alt+Shift+F13 and F14 with keybd_event, which no program uses. It waits for 15 s without keyboard or mouse input (up to COPYCLIP_IDLE_WAIT_S seconds) first so it cannot garble typing.
"""

from __future__ import annotations

import ctypes
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.error
import urllib.request
from ctypes import wintypes

EXE = os.path.abspath(os.environ.get("COPYCLIP_RUST_EXE", "")) if os.environ.get("COPYCLIP_RUST_EXE") else ""
ENABLED = os.environ.get("COPYCLIP_SYSTEM_TESTS") == "1" and os.path.isfile(EXE)

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
VK_CONTROL, VK_MENU, VK_SHIFT, VK_F13, VK_F14, VK_F15 = 0x11, 0x12, 0x10, 0x7C, 0x7D, 0x7E


class LASTINPUTINFO(ctypes.Structure):
    _fields_ = [("cbSize", wintypes.UINT), ("dwTime", wintypes.DWORD)]


def idle_seconds() -> float:
    info = LASTINPUTINFO()
    info.cbSize = ctypes.sizeof(info)
    user32.GetLastInputInfo(ctypes.byref(info))
    kernel32.GetTickCount.restype = wintypes.DWORD
    return ((kernel32.GetTickCount() - info.dwTime) & 0xFFFFFFFF) / 1000.0


def press(vk: int) -> None:
    mods = (VK_CONTROL, VK_MENU, VK_SHIFT)
    for m in mods:
        user32.keybd_event(m, 0, 0, 0)
    user32.keybd_event(vk, 0, 0, 0)
    user32.keybd_event(vk, 0, 2, 0)
    for m in reversed(mods):
        user32.keybd_event(m, 0, 2, 0)


def wait_for(predicate, timeout=3.0, step=0.01):
    end = time.time() + timeout
    while time.time() < end:
        value = predicate()
        if value:
            return value
        time.sleep(step)
    return predicate()


@unittest.skipUnless(ENABLED, "set COPYCLIP_SYSTEM_TESTS=1 and COPYCLIP_RUST_EXE to a built copyclip.exe")
class RustHotkeysLive(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dir = tempfile.mkdtemp(prefix="cc-hotkeys-")
        cls.cfg = os.path.join(cls.dir, "config.json")
        with open(os.path.join(cls.dir, "copyclip.key"), "w") as f:
            f.write("b" * 64)
        cls.write_config({
            "devices": [], "domains": [], "adb": "adb", "key_file": "copyclip.key", "state_dir": "state", "push_port": 18390,
            "hotkeys": {"enabled": True, "allow_egress": False, "bindings": [
                {"id": "t-pause", "keys": "Ctrl+Alt+Shift+F13", "action": "pause-toggle"},
                {"id": "t-five", "keys": "Ctrl+Alt+Shift+F14", "action": "pause", "args": {"minutes": 5}},
                {"id": "t-bad", "keys": "A", "action": "pause-toggle"},
            ]},
        })
        logs = os.path.join(cls.dir, "logs")
        cls.proc = subprocess.Popen([EXE, "--no-clipboard", "--instance", "hotkeytest", "--config", cls.cfg, "--logs-dir", logs],
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=0x08000000)
        control = os.path.join(cls.dir, "state", "control.json")
        if not wait_for(lambda: os.path.isfile(control), 30):
            cls.proc.kill()
            raise RuntimeError("the isolated instance never wrote control.json")
        time.sleep(0.5)
        info = json.load(open(control))
        cls.base = f"http://127.0.0.1:{info['port']}"
        cls.token = info["token"]
        deadline = time.time() + float(os.environ.get("COPYCLIP_IDLE_WAIT_S", "40"))
        while idle_seconds() < 15 and time.time() < deadline:
            time.sleep(1)
        if idle_seconds() < 15:
            cls.tearDownClass()
            raise unittest.SkipTest("the keyboard is in use, run again when the desktop is quiet")

    @classmethod
    def tearDownClass(cls):
        try:
            cls.call("POST", "/api/quit", {})
            cls.proc.wait(timeout=10)
        except Exception:
            cls.proc.kill()

    @classmethod
    def write_config(cls, cfg):
        with open(cls.cfg, "w") as f:
            json.dump(cfg, f)

    @classmethod
    def call(cls, method, path, body=None):
        req = urllib.request.Request(cls.base + path, method=method, headers={"X-CopyClip-Token": cls.token, "Content-Type": "application/json"},
                                     data=None if body is None else json.dumps(body).encode())
        try:
            with urllib.request.urlopen(req, timeout=10) as r:
                return r.status, json.loads(r.read() or b"{}")
        except urllib.error.HTTPError as e:
            return e.code, json.loads(e.read() or b"{}")

    def paused(self):
        return self.call("GET", "/api/status")[1]["paused"]

    def set_resumed(self):
        self.call("POST", "/api/pause", {"paused": False})
        self.assertFalse(self.paused())
        time.sleep(0.4)

    def test_01_registered_and_bad_binding_reported(self):
        code, body = self.call("GET", "/api/hotkeys")
        self.assertEqual(code, 200)
        self.assertTrue(body["available"])
        states = {s["id"]: s["state"] for s in body["status"] if s["id"]}
        self.assertEqual(states, {"t-pause": "registered", "t-five": "registered"})
        self.assertTrue(any(s["state"] == "invalid" for s in body["status"]), body["status"])

    def test_02_a_real_key_press_runs_the_action_quickly(self):
        self.set_resumed()
        start = time.time()
        press(VK_F13)
        self.assertTrue(wait_for(self.paused, 3), "the press did not pause sync")
        latency = time.time() - start
        print(f"press to action about {latency * 1000:.0f} ms (includes the status poll)")
        self.assertLess(latency, 1.0)
        time.sleep(0.4)
        press(VK_F13)
        self.assertTrue(wait_for(lambda: not self.paused(), 3), "the second press did not resume sync")
        last = self.call("GET", "/api/status")[1]["hotkeys"]["last"]
        self.assertEqual(last["id"], "t-pause")
        self.assertNotIn("F13", json.dumps(last))

    def test_03_rapid_repeats_are_debounced(self):
        self.set_resumed()
        for _ in range(4):
            press(VK_F13)
            time.sleep(0.03)
        time.sleep(0.6)
        self.assertTrue(self.paused(), "one press should have paused and the repeats been ignored")
        self.set_resumed()

    def test_04_pause_action_with_minutes(self):
        self.set_resumed()
        press(VK_F14)
        self.assertTrue(wait_for(self.paused, 3))
        until = self.call("GET", "/api/status")[1]["paused_until"]
        self.assertTrue(240 < until - time.time() <= 300, until)
        self.set_resumed()

    def test_05_the_api_refuses_unsafe_or_reserved_settings(self):
        before = open(self.cfg).read()
        cases = [
            {"bindings": [{"id": "x", "keys": "Win+L", "action": "pause-toggle"}]},
            {"bindings": [{"id": "x", "keys": "A", "action": "pause-toggle"}]},
            {"bindings": [{"id": "x", "keys": "Ctrl+Alt+Q", "action": "run-program", "args": {"cmd": "calc"}}]},
            {"bindings": [{"id": "x", "keys": "Ctrl+Alt+Q", "action": "open", "args": {"route": "../x"}}]},
            {"bindings": [{"id": "x", "keys": "Ctrl+Alt+Q", "action": "send-clipboard"}]},
            {"bindings": [{"id": "x", "keys": "Ctrl+Alt+Q", "action": "pause-toggle", "extra": 1}]},
            {"colour": "red"},
        ]
        for body in cases:
            code, resp = self.call("PUT", "/api/hotkeys", body)
            self.assertEqual(code, 422, body)
            self.assertTrue(resp["problems"], body)
        self.assertEqual(open(self.cfg).read(), before, "a refused change must not touch the file")

    def test_06_a_key_held_by_another_program_is_reported_as_a_conflict(self):
        user32.RegisterHotKey(None, 4242, 0x2 | 0x1 | 0x4, VK_F15)
        try:
            code, body = self.call("PUT", "/api/hotkeys", {"bindings": [
                {"id": "t-pause", "keys": "Ctrl+Alt+Shift+F13", "action": "pause-toggle"},
                {"id": "t-taken", "keys": "Ctrl+Alt+Shift+F15", "action": "pause-toggle"}]})
            self.assertEqual(code, 200, body)
            states = {s["id"]: s["state"] for s in body["status"] if s["id"]}
            self.assertEqual(states, {"t-pause": "registered", "t-taken": "conflict"})
        finally:
            user32.UnregisterHotKey(None, 4242)

    def test_07_switching_hotkeys_off_releases_the_keys(self):
        code, body = self.call("PUT", "/api/hotkeys", {"enabled": False})
        self.assertEqual(code, 200)
        self.assertTrue(all(s["state"] in ("disabled", "invalid") for s in body["status"]))
        self.set_resumed()
        press(VK_F13)
        time.sleep(0.6)
        self.assertFalse(self.paused(), "a disabled hotkey must do nothing")
        self.call("PUT", "/api/hotkeys", {"enabled": True})
        press(VK_F13)
        self.assertTrue(wait_for(self.paused, 3), "re-enabled hotkey should work again")
        self.set_resumed()

    def test_08_egress_needs_the_opt_in_and_only_then(self):
        send = {"id": "t-send", "keys": "Ctrl+Alt+Shift+F16", "action": "send-clipboard"}
        code, _ = self.call("PUT", "/api/hotkeys", {"allow_egress": False, "bindings": [send]})
        self.assertEqual(code, 422)
        code, body = self.call("PUT", "/api/hotkeys", {"allow_egress": True, "bindings": [send]})
        self.assertEqual(code, 200, body)
        self.call("PUT", "/api/hotkeys", {"allow_egress": False, "bindings": []})


if __name__ == "__main__":
    unittest.main(verbosity=2)
