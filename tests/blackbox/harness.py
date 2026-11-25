"""Drives a CopyClip daemon from the outside only: its control API, its push port and fake TCP devices.

The daemon under test is any executable that accepts the black-box flags:

    <command> --headless --no-clipboard --instance blackbox --config <file> --logs-dir <dir>

Python passes with `python windows_app/tray.py`, the Rust build with `rust/target/debug/copyclip.exe`. Nothing here imports the daemon's code, so the same suites judge both implementations.
"""

from __future__ import annotations

import atexit
import base64
import json
import os
import queue
import shlex
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, ROOT)

from transports import framing  # noqa: E402  (pure functions, no daemon state)

KEY_TEXT = "b" * 64
KEY = KEY_TEXT.encode()
ENV_CMD = "COPYCLIP_BLACKBOX_CMD"


def free_port() -> int:
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def wait_until(predicate, timeout: float = 10.0, step: float = 0.05):
    end = time.time() + timeout
    while time.time() < end:
        value = predicate()
        if value:
            return value
        time.sleep(step)
    return predicate()


class FakeDevice:
    """A ClipBridge peer on the TCP tier. The daemon dials it, so it accepts every reconnect."""

    def __init__(self, name: str) -> None:
        self.name = name
        self.srv = socket.socket()
        self.srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.srv.bind(("127.0.0.1", 0))
        self.srv.listen(4)
        self.port = self.srv.getsockname()[1]
        self.received: "queue.Queue[str]" = queue.Queue()
        self.lines: list[str] = []
        self.connected = threading.Event()
        self.handshakes = 0
        self._f = None
        self._tx = 0
        self._lock = threading.Lock()
        self._stop = False
        self._inbound: dict = {}
        self.current = f"baseline-{name}"
        self.answered_get = threading.Event()
        threading.Thread(target=self._accept_loop, daemon=True, name=f"fake-{name}").start()

    def _accept_loop(self) -> None:
        while not self._stop:
            try:
                conn, _ = self.srv.accept()
            except OSError:
                return
            threading.Thread(target=self._serve, args=(conn,), daemon=True).start()

    def _serve(self, conn: socket.socket) -> None:
        conn.settimeout(None)
        f = conn.makefile("rwb", buffering=0)
        try:
            nonce = framing.new_nonce()
            f.write(f"HELLO {nonce}\n".encode())
            auth = f.readline().decode().strip()
            if auth != f"AUTH {framing.challenge_response(KEY, nonce)}":
                f.write(b"AUTH-FAIL\n")
                return
            f.write(b"AUTH-OK\n")
            chall = f.readline().decode().strip()
            if not chall.startswith("CHALLENGE "):
                return
            f.write(f"RESPONSE {framing.challenge_response(KEY, chall.split(' ', 1)[1])}\n".encode())
            with self._lock:
                self._f, self._tx = f, 0
            self.handshakes += 1
            self.send("READY 36")
            self.connected.set()
            rx = 0
            for raw in f:
                line = raw.decode("utf-8", "replace").rstrip("\r\n")
                if not line:
                    continue
                rx, payload = framing.open_frame(KEY, line, rx)
                self.lines.append(payload)
                self.received.put(payload)
                self._answer(payload)
        except (OSError, framing.AuthError, ValueError):
            pass
        finally:
            with self._lock:
                if self._f is f:
                    self._f = None
                    self.connected.clear()
            try:
                conn.close()
            except OSError:
                pass

    def _answer(self, payload: str) -> None:
        verb = payload.split(" ", 1)[0]
        if verb in ("SET", "SETS"):
            self.send("ACK set")
        elif verb == "PING":
            self.send("PONG")
        elif verb == "GET":
            self.send_clip(self.current)
            self.answered_get.set()
        elif verb == "SETB":
            _, tid, _mime, _sha, _size, n = payload.split(" ")[:6]
            self._inbound[tid] = int(n)
        elif verb == "SETC":
            _, tid, idx = payload.split(" ")[:3]
            idx = int(idx)
            if (idx + 1) % 8 == 0:
                self.send(f"ACK setc {tid} {idx}")
            if idx + 1 == self._inbound.get(tid):
                self.send("ACK set")

    def send(self, line: str) -> None:
        with self._lock:
            if self._f is None:
                raise OSError(f"{self.name} has no live connection")
            self._tx += 1
            self._f.write((framing.seal(KEY, self._tx, line) + "\n").encode())

    def send_clip(self, text: str, sensitive: bool = False) -> None:
        self.current = text
        self.send(f"CLIP text/plain {1 if sensitive else 0} {base64.b64encode(text.encode()).decode()}")

    def expect(self, prefix: str, timeout: float = 8.0) -> str | None:
        """The next line from the daemon that starts with `prefix`, skipping others."""
        end = time.time() + timeout
        while time.time() < end:
            try:
                line = self.received.get(timeout=max(0.01, end - time.time()))
            except queue.Empty:
                return None
            if line.startswith(prefix):
                return line
        return None

    def drain(self) -> None:
        while True:
            try:
                self.received.get_nowait()
            except queue.Empty:
                return

    def close(self) -> None:
        self._stop = True
        try:
            self.srv.close()
        except OSError:
            pass


class PushClient:
    """The device side of the push listener handshake, mutual since BUG-026."""

    def __init__(self, port: int, key: bytes = KEY, challenge: bool = True, timeout: float = 5.0) -> None:
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=timeout)
        self.f = self.sock.makefile("rwb", buffering=0)
        self.hub_proved_key = None
        hello = self.f.readline().decode().strip()
        self.hello = hello
        if not hello.startswith("HELLO "):
            self.auth_reply = ""
            return
        self.f.write(f"AUTH {framing.challenge_response(key, hello.split(' ', 1)[1])}\n".encode())
        self.auth_reply = self.f.readline().decode().strip()
        if self.auth_reply == "AUTH-OK" and challenge:
            mine = framing.new_nonce()
            self.f.write(f"CHALLENGE {mine}\n".encode())
            resp = self.f.readline().decode().strip()
            self.hub_proved_key = resp.startswith("RESPONSE ") and framing.verify_challenge(key, mine, resp.split(" ", 1)[1])

    def frame(self, payload: str, key: bytes = KEY, seq: int = 1) -> None:
        self.f.write((framing.seal(key, seq, payload) + "\n").encode())

    def reply(self) -> str:
        try:
            return self.f.readline().decode().strip()
        except (ConnectionError, socket.timeout):
            return ""

    def close(self) -> None:
        for obj in (self.f, self.sock):
            try:
                obj.close()
            except OSError:
                pass


class Target:
    """One daemon under test with its own temp config, key, state, logs and two fake devices."""

    def __init__(self, command: str) -> None:
        self.command = command
        self.tmp = tempfile.mkdtemp(prefix="copyclip-blackbox-")
        self.dev1 = FakeDevice("dev1")
        self.dev2 = FakeDevice("dev2")
        self.push_port = free_port()
        self.state_dir = os.path.join(self.tmp, "state")
        self.logs_dir = os.path.join(self.tmp, "logs")
        self.config_path = os.path.join(self.tmp, "config.json")
        self.key_path = os.path.join(self.tmp, "copyclip.key")
        with open(self.key_path, "w", encoding="utf-8") as fh:
            fh.write(KEY_TEXT)
        self.config = {
            "devices": [{"name": d.name, "transport": "tcp", "device": f"127.0.0.1:{d.port}",
                         "tcp_host": "127.0.0.1", "tcp_port": d.port, "enabled": True}
                        for d in (self.dev1, self.dev2)],
            "domains": [],
            "key_file": self.key_path, "state_dir": self.state_dir, "push_port": self.push_port,
            "hub_ip": "127.0.0.1", "allow_images": True, "autostart": False, "log_level": "DEBUG",
            "screenshot_backup_dir": "", "camera_backup": False, "reconnect_min_s": 0.2,
            "reconnect_max_s": 1.0, "ack_timeout_s": 3.0, "dedup_ttl_s": 2.0,
        }
        with open(self.config_path, "w", encoding="utf-8") as fh:
            json.dump(self.config, fh, indent=2)
        argv = shlex.split(command, posix=False)
        argv = [a.strip('"') for a in argv]
        argv += ["--headless", "--no-clipboard", "--instance", "blackbox",
                 "--config", self.config_path, "--logs-dir", self.logs_dir]
        flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        self.output: list[str] = []
        self.proc = subprocess.Popen(argv, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                     creationflags=flags)
        threading.Thread(target=self._drain_output, daemon=True).start()
        ctl = wait_until(self._read_control, timeout=30)
        if not ctl:
            self.stop()
            raise RuntimeError(f"daemon never wrote control.json; output: {''.join(self.output)[-2000:]}")
        self.port, self.token = int(ctl["port"]), ctl["token"]
        if not (self.dev1.connected.wait(20) and self.dev2.connected.wait(20)):
            self.stop()
            raise RuntimeError("daemon did not connect to both fake devices")
        # The first clip after a connect is the device's baseline and is not routed, exactly as with a real phone.
        if not (self.dev1.answered_get.wait(10) and self.dev2.answered_get.wait(10)):
            self.stop()
            raise RuntimeError("daemon never asked the fake devices for their current clip")
        time.sleep(0.5)
        self.dev1.drain()
        self.dev2.drain()

    def _drain_output(self) -> None:
        for raw in self.proc.stdout:
            self.output.append(raw.decode("utf-8", "replace"))

    def _read_control(self):
        try:
            with open(os.path.join(self.state_dir, "control.json"), encoding="utf-8") as fh:
                return json.load(fh)
        except (OSError, ValueError):
            return None

    # -- control API -------------------------------------------------------
    @property
    def base(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def request(self, method: str, path: str, body=None, *, token: str | None = "default",
                headers: dict | None = None, raw: bytes | None = None, timeout: float = 10.0):
        """(status, parsed JSON or bytes, headers). Never raises on an HTTP error status."""
        hdrs = dict(headers or {})
        if token == "default":
            token = self.token
        if token:
            hdrs.setdefault("X-CopyClip-Token", token)
        data = raw
        if body is not None:
            data = json.dumps(body).encode()
            hdrs.setdefault("Content-Type", "application/json")
        req = urllib.request.Request(self.base + path, data=data, method=method, headers=hdrs)
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                status, payload, rh = resp.status, resp.read(), dict(resp.headers)
        except urllib.error.HTTPError as exc:
            status, payload, rh = exc.code, exc.read(), dict(exc.headers)
        ctype = rh.get("Content-Type", "")
        if ctype.startswith("application/json"):
            payload = json.loads(payload.decode() or "null")
        return status, payload, rh

    def api(self, method: str, path: str, body=None):
        status, payload, _ = self.request(method, path, body)
        if status != 200:
            raise AssertionError(f"{method} {path} -> {status} {payload}")
        return payload

    def activity(self) -> list[dict]:
        return self.api("GET", "/api/activity?limit=50")["events"]

    def log_text(self) -> str:
        try:
            with open(os.path.join(self.logs_dir, "copyclip.log"), encoding="utf-8", errors="replace") as fh:
                return fh.read()
        except OSError:
            return ""

    # -- lifecycle ---------------------------------------------------------
    def stop(self) -> None:
        if self.proc.poll() is None:
            try:
                self.request("POST", "/api/quit", {}, timeout=3)
            except Exception:
                pass
            try:
                self.proc.wait(10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(5)
        for d in (self.dev1, self.dev2):
            d.close()
        shutil.rmtree(self.tmp, ignore_errors=True)


_TARGET: Target | None = None


def target() -> Target:
    global _TARGET
    if _TARGET is None:
        cmd = os.environ.get(ENV_CMD)
        if not cmd:
            raise unittest_skip(f"set {ENV_CMD} or run tools/run_tests.py --blackbox")
        _TARGET = Target(cmd)
        atexit.register(_TARGET.stop)
    return _TARGET


def unittest_skip(msg: str):
    import unittest
    return unittest.SkipTest(msg)
