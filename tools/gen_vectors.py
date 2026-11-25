"""Regenerate tests/vectors/*.json from the Python implementation, which is the oracle for the Rust port.

    python tools/gen_vectors.py          # rewrite the files
    python tools/gen_vectors.py --check  # exit 1 if a file would change

Every expected value comes from running the Python code, never from hand-written guesses. tests/unit/test_vectors.py replays the files against Python, and the Rust crates replay the same files, so both implementations are held to one table.
"""

from __future__ import annotations

import argparse
import base64
import binascii
import json
import logging
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)

from core import activity, config as cfgmod, logsetup  # noqa: E402
from core.models import ClipPayload  # noqa: E402
from transports import framing  # noqa: E402

OUT_DIR = os.path.join(ROOT, "tests", "vectors")
KEY_TEXT = "k" * 32
OTHER_KEY_TEXT = "z" * 32


def _framing() -> dict:
    key = KEY_TEXT.encode()
    seal_cases = []
    for seq, payload in [(1, "SET hello"), (7, "PING"), (1, ""), (3, "CLIP مرحبا \U0001F600 a  b"),
                         (42, "PUSH phone text/plain 0 aGk="), (9007199254740991, "x")]:
        seal_cases.append({"seq": seq, "payload": payload, "frame": framing.seal(key, seq, payload)})
    good = framing.seal(key, 5, "SET a")
    open_cases = []

    def add_open(raw: str, last_seq: int, note: str) -> None:
        try:
            seq, payload = framing.open_frame(key, raw, last_seq)
            open_cases.append({"raw": raw, "last_seq": last_seq, "ok": True, "seq": seq, "payload": payload, "note": note})
        except framing.AuthError:
            open_cases.append({"raw": raw, "last_seq": last_seq, "ok": False, "note": note})

    add_open(good, 0, "valid frame")
    add_open(good, 4, "seq one above last")
    add_open(good, 5, "replay of the same seq")
    add_open(good, 9, "reordered, older seq")
    add_open(good[:-1] + "b", 0, "tampered payload")
    add_open(framing.seal(OTHER_KEY_TEXT.encode(), 5, "SET a"), 0, "sealed with another key")
    add_open(framing.seal(key, 2, ""), 0, "empty payload")
    seq_mac = framing.seal(key, 2, "").rsplit(" ", 1)[0]
    add_open(seq_mac, 0, "two fields, payload missing entirely")
    for raw in ("", "justone", "abc def ghi", "-", "x " + "0" * 64 + " p"):
        add_open(raw, 0, "malformed")
    add_open(good.upper(), 0, "uppercase hex MAC is rejected")
    challenge_cases = [{"nonce": n, "response": framing.challenge_response(key, n)}
                       for n in ("00112233445566778899aabbccddeeff", "nonce with spaces", "")]
    return {"_about": "HMAC-SHA256 framing and challenge vectors. The key is the ASCII text of key_text, used as raw bytes, never hex-decoded.",
            "key_text": KEY_TEXT, "seal": seal_cases, "open": open_cases, "challenge": challenge_cases}


def _b64_lenient(s: str):
    try:
        return {"ok": True, "hex": base64.b64decode(s).hex()}
    except (binascii.Error, ValueError) as exc:
        return {"ok": False, "error": type(exc).__name__}


def _wire() -> dict:
    from tests.fakes import FakeTransport
    from nodes.android_node import AndroidNode

    out_text = []
    for text, sensitive in [("hello é", False), ("123456", True), ("", False), ("line1\r\nline2", False),
                            ("مرحبا \U0001F600", False)]:
        p = ClipPayload.from_text(text, "laptop", sensitive=sensitive)
        out_text.append({"text": text, "sensitive": sensitive, "line": f"{'SETS' if sensitive else 'SET'} {p.to_b64()}"})

    def node():
        n = AndroidNode("phone", transport_factory=FakeTransport)
        n._transport = FakeTransport()
        n._connected = True
        clips, descs = [], []
        n.subscribe(clips.append, descs.append)
        return n, clips, descs

    inbound = []
    b = lambda raw: base64.b64encode(raw).decode()  # noqa: E731
    lines = [f"CLIP text/plain 0 {b(b'hi')}", f"CLIP text/plain 1 {b(b'123456')}",
             f"CLIP text/plain 0 {b('مرحبا \U0001F600'.encode())}",
             f"CLIP text/html 0 {b(b'<b>x</b>')}", "CLIP text/plain 0 aGk", "CLIP text/plain 0 aG k=",
             "CLIP", "CLIP text/plain 0", "CLIP text/plain 0 !!!notbase64@@@",
             "DESC text/plain 0 1700000000 " + "a" * 64 + " 42", "DESC text/plain 0 5 " + "b" * 64,
             "DESC image/png 1 9 " + "c" * 64 + " 0 extra", "DESC text/plain", "DESC text/plain 0 notanint " + "c" * 64,
             "CLIPB x", "CLIPB x image/png 0 sha NaN 1", "BOGUS verb", ""]
    logging.disable(logging.CRITICAL)
    try:
        for line in lines:
            n, clips, descs = node()
            n._handle(line)
            entry = {"line": line, "clip": None, "desc": None}
            if clips:
                c = clips[0]
                entry["clip"] = {"mime": c.mime, "sensitive": c.sensitive, "hex": c.data.hex(), "sha256": c.sha256}
            if descs:
                d = descs[0]
                entry["desc"] = {"mime": d.mime, "sensitive": d.sensitive, "ts": d.ts, "sha256": d.sha256, "char_len": d.char_len}
            inbound.append(entry)
    finally:
        logging.disable(logging.NOTSET)

    b64_cases = [{"input": s, **_b64_lenient(s)} for s in
                 ("aGk=", "aGk", "aG k=", "a\nG\tk=", "aGk=trailing", "aGk==", "a===", "a", "ab", "abc", "abcd",
                  "!!!notbase64@@@", "", "====", "aGk=é", "YWJj ZGVm", "YW=Jj")]
    return {"_about": "ClipBridge line protocol as AndroidNode speaks it. clip and desc are null when the line is dropped.",
            "outbound_text": out_text, "inbound": inbound,
            "_b64": "Python base64.b64decode without validate: non-alphabet ASCII is skipped, padding ends the input, non-ASCII text is an error.",
            "b64_lenient": b64_cases}


def _config() -> dict:
    cases = []

    def add(name: str, raw: dict) -> None:
        cfg = cfgmod.with_defaults(json.loads(json.dumps(raw)))
        cases.append({"name": name, "raw": raw, "problems": cfgmod.validate(cfg)})

    dev = {"name": "phone", "transport": "adb", "device": "100.64.0.11:5555"}
    add("defaults", {})
    add("one device", {"devices": [dev]})
    add("bool fields wrong type", {"allow_images": 1, "autostart": "yes", "activity_previews": None})
    add("integer fields", {"max_chars": 0, "max_image_bytes": 2_000_000_000, "image_chunk_bytes": 100, "push_port": 80})
    add("integer given as float", {"max_chars": 5.0, "push_port": 8387.5})
    add("bool where number expected", {"max_chars": True, "dedup_ttl_s": False})
    add("number ranges", {"sensitive_wipe_s": 0.5, "dedup_ttl_s": 100000, "reconnect_min_s": 0.05, "idle_ping_s": 4000,
                          "ack_timeout_s": 0.1})
    add("large out of range values", {"max_chars": 100_000_000, "max_image_bytes": 1_073_741_825, "image_chunk_bytes": 2_000_000})
    add("reconnect order", {"reconnect_min_s": 10, "reconnect_max_s": 5})
    add("log level and tray click", {"log_level": "verbose", "tray_left_click": "menu"})
    add("log level lower case is fine", {"log_level": "debug"})
    add("text fields", {"adb": 5, "hub_ip": None, "screenshot_backup_dir": ["x"]})
    add("denylist not a list", {"denylist_regex": "abc"})
    add("denylist bad pattern", {"denylist_regex": ["ok", "(unclosed"]})
    add("screenshot paths", {"device_screenshot_paths": {"phone": 5}})
    add("devices not a list", {"devices": {"name": "phone"}})
    add("device problems", {"devices": [dev, dict(dev), {"name": "laptop", "device": "x"}, {"name": "bad name!", "device": ""},
                                        {"name": "t", "transport": "udp", "device": "h", "enabled": "y", "label": "x" * 61}, "notadict"]})
    add("domains", {"devices": [dev], "domains": [{"name": "s", "members": ["phone", "ghost"]}, {"name": 5},
                                                  {"name": "e", "members": []}]})
    add("domains not a list", {"devices": [dev], "domains": "x"})
    add("v1 migration", {"device": "100.64.0.11:5555", "transport": "adb"})
    defaults = {k: v for k, v in cfgmod.DEFAULT_CONFIG.items()}
    return {"_about": "core.config.validate(with_defaults(raw)). problems are the exact strings the window shows.",
            "defaults": defaults, "hot_reloadable": sorted(cfgmod.HOT_RELOADABLE), "cases": cases}


def _activity() -> dict:
    rows = []
    combos = [[], ["delivered"], ["deferred"], ["mirrored"], ["delivered", "rejected"], ["mirrored", "queued"],
              ["paused"], ["superseded"], ["paused", "superseded"], ["queued"], ["queued", "paused"], ["rejected"],
              ["rejected", "queued"], ["failed"], ["failed", "paused"], ["unavailable"], ["delivered", "failed"]]
    for statuses in combos:
        targets = [{"node": f"n{i}", "status": s} for i, s in enumerate(statuses)]
        rows.append({"statuses": statuses, "override": None, "expected": activity.overall_status(targets)})
    rows.append({"statuses": ["delivered"], "override": "paused", "expected": activity.overall_status([{"node": "a", "status": "delivered"}], "paused")})
    return {"_about": "core.activity.overall_status(targets, override).", "preview_chars": activity.PREVIEW_CHARS,
            "keep_text_chars": activity.KEEP_TEXT_CHARS, "overall_status": rows}


def _identity() -> dict:
    cases = []
    for text in ("hello", "", "line1\r\nline2", "line1\nline2", "é", "\U0001F600", "a\u0000b", "�"):
        p = ClipPayload.from_text(text, "laptop")
        cases.append({"text": text, "sha256": p.sha256, "short": p.short, "char_len": p.char_len, "size": p.size})
    raw = bytes(range(256))
    img = ClipPayload(mime="image/png", data=raw, origin="laptop")
    return {"_about": "Content identity is SHA-256 of the payload bytes only, mime excluded. char_len counts code points for text and bytes otherwise.",
            "text": cases, "binary": [{"hex": raw.hex(), "mime": "image/png", "sha256": img.sha256, "char_len": img.char_len}]}


def _logfold() -> dict:
    class Clock:
        now = 0.0

        def __call__(self):
            return self.now

    class Capture(logging.Handler):
        def __init__(self):
            super().__init__()
            self.lines = []

        def emit(self, record):
            self.lines.append(f"{record.levelname} {record.name}: {record.getMessage()}")

    script = [(0, "copyclip.node.android", "WARNING", "[pixel] connect failed"),
              (1, "copyclip.node.android", "WARNING", "[pixel] connect failed"),
              (2, "copyclip.node.android", "WARNING", "[pixel] connect failed"),
              (3, "copyclip.hub", "INFO", "laptop -> phone: 5 chars"),
              (4, "copyclip.hub", "INFO", "laptop -> phone: 5 chars"),
              (70, "copyclip.hub", "INFO", "laptop -> phone: 5 chars"),
              (71, "copyclip.hub", "INFO", "laptop -> phone: 5 chars"),
              (72, "copyclip.hub", "WARNING", "laptop -> phone: 5 chars"),
              (73, "copyclip.win", "INFO", "x")]
    clock = Clock()
    cap = Capture()
    fold = logsetup.FoldingHandler(cap, window_s=60.0, clock=clock)
    for t, name, level, msg in script:
        clock.now = float(t)
        fold.handle(logging.LogRecord(name, getattr(logging, level), __file__, 0, msg, None, None))
    fold.flush()
    return {"_about": "FoldingHandler with a 60 s window. Each record is (monotonic seconds, logger, level, message). expected is what reaches the file, in order.",
            "format": logsetup.FORMAT, "date_format": logsetup.DATE_FORMAT, "window_s": 60.0,
            "records": [{"t": t, "logger": n, "level": lv, "message": m} for t, n, lv, m in script],
            "expected": cap.lines}


GENERATORS = {"framing.json": _framing, "wire.json": _wire, "config.json": _config, "activity.json": _activity,
              "identity.json": _identity, "logfold.json": _logfold}


def render(name: str) -> str:
    return json.dumps(GENERATORS[name](), indent=2, ensure_ascii=False) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()
    os.makedirs(OUT_DIR, exist_ok=True)
    stale = []
    for name in GENERATORS:
        text = render(name)
        path = os.path.join(OUT_DIR, name)
        current = open(path, encoding="utf-8").read() if os.path.exists(path) else None
        if current != text:
            stale.append(name)
            if not args.check:
                with open(path, "w", encoding="utf-8", newline="\n") as fh:
                    fh.write(text)
    if args.check:
        print("stale:", ", ".join(stale) if stale else "none")
        return 1 if stale else 0
    print("wrote", len(GENERATORS), "files" + (f", changed: {', '.join(stale)}" if stale else ", none changed"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
