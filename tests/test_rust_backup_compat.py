"""A password backup made by the previous release must restore on the new build.

NOTE: This guards library updates such as the encryption crates, because a changed default would lock users out of old backups.
NOTE: Set COPYCLIP_OLD_RUST_EXE to the previous release exe and COPYCLIP_RUST_EXE to the new build, both as full paths.
NOTE: Each instance is headless with its own mutex name, temp config, key and state, and never touches the clipboard or a device.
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

NEW_EXE = os.environ.get("COPYCLIP_RUST_EXE", "")
OLD_EXE = os.environ.get("COPYCLIP_OLD_RUST_EXE", "")
PAIRING_KEY, OTHER_KEY = "a" * 64, "c" * 64
PASSWORD = "correct horse battery"


class Instance:
    def __init__(self, exe: str, name: str, push_port: int, key: str) -> None:
        self.dir = tempfile.mkdtemp(prefix="cc-compat-")
        self.cfg = os.path.join(self.dir, "config.json")
        self.key = os.path.join(self.dir, "copyclip.key")
        self.write(self.key, key)
        self.write(self.cfg, json.dumps({"devices": [], "domains": [], "adb": "adb", "key_file": "copyclip.key", "state_dir": "state",
                                         "push_port": push_port, "autostart": False, "max_chars": 1000}))
        self.proc = subprocess.Popen([exe, "--headless", "--no-clipboard", "--instance", name, "--config", self.cfg, "--logs-dir", os.path.join(self.dir, "logs")],
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=0x08000000)
        self.info = self.wait_control()

    @staticmethod
    def write(path: str, text: str) -> None:
        with open(path, "w", encoding="utf-8") as fh:
            fh.write(text)

    @staticmethod
    def read(path: str) -> str:
        with open(path, encoding="utf-8") as fh:
            return fh.read()

    def wait_control(self) -> dict:
        path = os.path.join(self.dir, "state", "control.json")
        end = time.time() + 40
        while time.time() < end:
            try:
                self.info = json.loads(self.read(path))
                if self.call("/api/status")[0] == 200:
                    return self.info
            except (OSError, ValueError, KeyError, urllib.error.URLError, ConnectionError):
                pass
            time.sleep(0.2)
        raise RuntimeError("the isolated instance did not come up")

    def call(self, route: str, body: dict | None = None) -> tuple[int, dict]:
        req = urllib.request.Request(f"http://127.0.0.1:{self.info['port']}{route}", method="GET" if body is None else "POST",
                                     data=None if body is None else json.dumps(body).encode(),
                                     headers={"X-CopyClip-Token": self.info["token"], "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(req, timeout=30) as r:
                return r.status, json.loads(r.read() or b"{}")
        except urllib.error.HTTPError as e:
            with e:
                return e.code, json.loads(e.read() or b"{}")

    def stop(self) -> None:
        try:
            self.call("/api/quit", {})
        except Exception:
            self.proc.kill()
        time.sleep(1.5)
        shutil.rmtree(self.dir, ignore_errors=True)


@unittest.skipUnless(os.path.isfile(NEW_EXE) and os.path.isfile(OLD_EXE), "set COPYCLIP_RUST_EXE and COPYCLIP_OLD_RUST_EXE to built exes")
class BackupAcrossReleases(unittest.TestCase):
    def test_a_backup_from_the_old_build_restores_on_the_new_one(self):
        old = Instance(OLD_EXE, "compatold", 18395, PAIRING_KEY)
        new = Instance(NEW_EXE, "compatnew", 18396, OTHER_KEY)
        try:
            path = os.path.join(old.dir, "from-old.ccbackup")
            status, made = old.call("/api/backup/export", {"path": path, "password": PASSWORD})
            self.assertEqual((status, made["has_pairing_key"]), (200, True))
            self.assertEqual(new.call("/api/backup/preview", {"path": path, "password": "not the password"})[1]["state"], "wrong_password")
            status, preview = new.call("/api/backup/preview", {"path": path, "password": PASSWORD})
            self.assertEqual((status, preview["state"], preview["summary"]["has_pairing_key"]), (200, "ready", True))
            old_token = new.info["token"]
            status, done = new.call("/api/backup/restore", {"path": path, "password": PASSWORD})
            self.assertEqual((status, done["restarting"]), (200, True))
            end = time.time() + 40
            while new.info["token"] == old_token and time.time() < end:
                try:
                    new.wait_control()
                except RuntimeError:
                    break
            self.assertEqual(new.read(new.key), PAIRING_KEY)
            self.assertEqual(json.loads(new.read(new.cfg))["max_chars"], 1000)
        finally:
            new.stop()
            old.stop()

    def test_a_backup_from_the_new_build_restores_on_the_old_one(self):
        new = Instance(NEW_EXE, "compatnew2", 18397, PAIRING_KEY)
        old = Instance(OLD_EXE, "compatold2", 18398, OTHER_KEY)
        try:
            path = os.path.join(new.dir, "from-new.ccbackup")
            status, made = new.call("/api/backup/export", {"path": path, "password": PASSWORD})
            self.assertEqual((status, made["has_pairing_key"]), (200, True))
            status, preview = old.call("/api/backup/preview", {"path": path, "password": PASSWORD})
            self.assertEqual((status, preview["state"]), (200, "ready"))
        finally:
            old.stop()
            new.stop()


if __name__ == "__main__":
    unittest.main(verbosity=2)
