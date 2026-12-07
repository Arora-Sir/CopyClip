"""Back up and restore on an isolated Rust instance.

NOTE: The instance is headless with its own mutex name, temp config, key and state, and never touches the clipboard or a device.
NOTE: Run it with COPYCLIP_RUST_EXE set to the full path of a built copyclip.exe.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
import time
import unittest
import urllib.error
import urllib.request

EXE = os.environ.get("COPYCLIP_RUST_EXE", "")
OLD_KEY, NEW_KEY = "a" * 64, "c" * 64
PASSWORD = "correct horse battery"


@unittest.skipUnless(os.path.isfile(EXE), "set COPYCLIP_RUST_EXE to a built copyclip.exe")
class RustBackup(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="cc-backup-")
        self.cfg = os.path.join(self.dir, "config.json")
        self.key = os.path.join(self.dir, "copyclip.key")
        self.write(self.key, OLD_KEY)
        self.write(self.cfg, json.dumps({"devices": [], "domains": [], "adb": "adb", "key_file": "copyclip.key", "state_dir": "state", "push_port": 18394, "autostart": False, "max_chars": 1000}))
        self.proc = subprocess.Popen([EXE, "--headless", "--no-clipboard", "--instance", "backuptest", "--config", self.cfg, "--logs-dir", os.path.join(self.dir, "logs")],
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=0x08000000)
        self.info = self.wait_control(None)

    def tearDown(self):
        try:
            self.call("/api/quit", {})
        except Exception:
            self.proc.kill()
        time.sleep(1.5)
        shutil.rmtree(self.dir, ignore_errors=True)

    @staticmethod
    def write(path, text):
        with open(path, "w", encoding="utf-8") as fh:
            fh.write(text)

    @staticmethod
    def read(path):
        with open(path, encoding="utf-8") as fh:
            return fh.read()

    def wait_control(self, old_token):
        path = os.path.join(self.dir, "state", "control.json")
        end = time.time() + 40
        while time.time() < end:
            try:
                info = json.loads(self.read(path))
                if info["token"] != old_token:
                    self.info = info
                    if self.call("/api/status")[0] == 200:
                        return info
            except (OSError, ValueError, KeyError, urllib.error.URLError, ConnectionError):
                pass
            time.sleep(0.2)
        raise RuntimeError("the isolated instance did not come up")

    def call(self, route, body=None):
        req = urllib.request.Request(f"http://127.0.0.1:{self.info['port']}{route}", method="GET" if body is None else "POST",
                                     data=None if body is None else json.dumps(body).encode(),
                                     headers={"X-CopyClip-Token": self.info["token"], "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(req, timeout=30) as r:
                return r.status, json.loads(r.read() or b"{}")
        except urllib.error.HTTPError as e:
            with e:
                return e.code, json.loads(e.read() or b"{}")

    def target(self, name):
        return os.path.join(self.dir, name)

    def test_plain_backup_has_no_key_and_no_program_path(self):
        path = self.target("plain.ccbackup")
        status, r = self.call("/api/backup/export", {"path": path, "include_logs": True})
        self.assertEqual((status, r["has_pairing_key"]), (200, False))
        text = self.read(path)
        self.assertNotIn(OLD_KEY, text)
        data = json.loads(text)
        self.assertNotIn("adb", data["settings"])
        self.assertIn("copyclip.log", data["logs"])

    def test_only_backup_files_can_be_written_or_read(self):
        for path in (self.cfg, self.target("evil.exe"), "relative.ccbackup", ""):
            status, _ = self.call("/api/backup/export", {"path": path})
            self.assertEqual(status, 400, path)
        self.assertEqual(self.call("/api/backup/preview", {"path": self.key})[0], 400)
        self.assertEqual(self.call("/api/backup/export", {"path": self.target("x.ccbackup"), "password": "short"})[0], 422)

    def test_protected_round_trip_restores_settings_and_key_but_not_paths(self):
        path = self.target("locked.ccbackup")
        status, r = self.call("/api/backup/export", {"path": path, "password": PASSWORD, "ui": {"theme": "dark"}})
        self.assertEqual((status, r["has_pairing_key"]), (200, True))
        self.assertNotIn(OLD_KEY, self.read(path))
        self.assertEqual(self.call("/api/backup/preview", {"path": path})[1]["state"], "needs_password")
        self.assertEqual(self.call("/api/backup/preview", {"path": path, "password": "not the password"})[1]["state"], "wrong_password")
        status, preview = self.call("/api/backup/preview", {"path": path, "password": PASSWORD})
        self.assertEqual((preview["state"], preview["summary"]["has_pairing_key"]), ("ready", True))

        changed = json.loads(self.read(self.cfg))
        changed.update({"max_chars": 5, "adb": "this-pc-adb"})
        self.write(self.cfg, json.dumps(changed))
        self.write(self.key, NEW_KEY)

        self.assertEqual(self.call("/api/backup/restore", {"path": path, "password": "not the password"})[0], 422)
        self.assertEqual(self.read(self.key), NEW_KEY, "a refused restore must change nothing")

        old_token = self.info["token"]
        status, done = self.call("/api/backup/restore", {"path": path, "password": PASSWORD})
        self.assertEqual((status, done["restarting"], done["ui"]), (200, True, {"theme": "dark"}))
        self.wait_control(old_token)
        restored = json.loads(self.read(self.cfg))
        self.assertEqual((restored["max_chars"], restored["adb"]), (1000, "this-pc-adb"))
        self.assertEqual(self.read(self.key), OLD_KEY)
        kept = done["safety_copy"]
        self.assertEqual(self.read(os.path.join(kept, "copyclip.key")), NEW_KEY)
        self.assertEqual(json.loads(self.read(os.path.join(kept, "config.json")))["max_chars"], 5)

    def test_a_damaged_or_foreign_file_is_refused(self):
        path = self.target("bad.ccbackup")
        for text in ("not json", json.dumps({"format": "copyclip-backup", "version": 1, "settings": {"push_port": "nope"}})):
            self.write(path, text)
            before = self.read(self.cfg)
            self.assertEqual(self.call("/api/backup/preview", {"path": path})[0], 422)
            self.assertEqual(self.call("/api/backup/restore", {"path": path})[0], 422)
            self.assertEqual(self.read(self.cfg), before)


if __name__ == "__main__":
    unittest.main(verbosity=2)
