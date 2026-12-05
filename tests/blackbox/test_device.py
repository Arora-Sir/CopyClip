"""TCP device protocol as the daemon speaks it: CONF on connect, routing, ACK waits, chunked images. Black-box only."""

import base64
import hashlib
import json
import time
import unittest

from tests.blackbox.harness import target, wait_until


def b64(raw: bytes) -> str:
    return base64.b64encode(raw).decode()


class DeviceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.t = target()

    def test_conf_is_sent_on_connect(self):
        # The first CONF right after connect carries defaults; the one that follows carries the key and the real push port.
        confs = [json.loads(base64.b64decode(l.split(" ", 1)[1])) for l in self.t.dev1.lines if l.startswith("CONF ")]
        self.assertGreaterEqual(len(confs), 1)
        body = next((c for c in reversed(confs) if "key_hex" in c), None)
        self.assertIsNotNone(body, confs)
        self.assertEqual(body["device_name"], "dev1")
        self.assertEqual(body["push_port"], self.t.push_port)
        self.assertEqual(body["hub_host"], "127.0.0.1")
        self.assertIn("max_image_bytes", body)
        self.assertIn("key_hex", body)

    def test_device_clip_reaches_the_other_device_and_activity(self):
        text = f"from dev1 {time.time()}"
        self.t.dev2.drain()
        self.t.dev1.send_clip(text)
        self.assertEqual(self.t.dev2.expect(f"SET {b64(text.encode())}"), f"SET {b64(text.encode())}")
        ev = wait_until(lambda: next((e for e in self.t.activity() if e.get("preview") == text), None))
        self.assertEqual(ev["origin"], "dev1")
        self.assertEqual(ev["kind"], "text")
        self.assertEqual(ev["fingerprint"], hashlib.sha256(text.encode()).hexdigest()[:12])

    def test_same_clip_twice_is_not_resent(self):
        text = f"dedup {time.time()}"
        self.t.dev2.drain()
        self.t.dev1.send_clip(text)
        self.assertIsNotNone(self.t.dev2.expect("SET "))
        self.t.dev1.send_clip(text)
        self.assertIsNone(self.t.dev2.expect("SET ", timeout=1.5))

    def test_sensitive_clip_is_skipped_by_default(self):
        text = f"123456-{int(time.time())}"
        self.t.dev2.drain()
        self.t.dev1.send_clip(text, sensitive=True)
        self.assertIsNone(self.t.dev2.expect("SET", timeout=1.5))
        ev = wait_until(lambda: next((e for e in self.t.activity() if e["sensitive"] and e["origin"] == "dev1"), None))
        self.assertEqual(ev["status"], "skipped")
        self.assertIsNone(ev["preview"])
        self.assertEqual(ev["fingerprint"], "")

    def test_chunked_image_from_device_is_reassembled_and_forwarded(self):
        data = bytes((i * 7) % 256 for i in range(150_000))
        sha = hashlib.sha256(data).hexdigest()
        chunk = 49_152
        parts = [data[i:i + chunk] for i in range(0, len(data), chunk)]
        self.t.dev2.drain()
        self.t.dev1.send(f"CLIPB t1 image/png 0 {sha} {len(data)} {len(parts)}")
        for idx, part in enumerate(parts):
            self.t.dev1.send(f"CLIPC t1 {idx} {b64(part)}")
        header = self.t.dev2.expect("SETB ", timeout=10)
        self.assertIsNotNone(header)
        _, tid, mime, got_sha, size, n = header.split(" ")
        self.assertEqual((mime, got_sha, int(size)), ("image/png", sha, len(data)))
        joined = []
        for _ in range(int(n)):
            line = self.t.dev2.expect(f"SETC {tid} ", timeout=10)
            self.assertIsNotNone(line)
            joined.append(line.split(" ", 3)[3])
        self.assertEqual(base64.b64decode("".join(joined)), data)

    def test_chunked_image_with_bad_hash_is_dropped(self):
        data = b"\x89PNG" + b"q" * 1000
        self.t.dev2.drain()
        self.t.dev1.send(f"CLIPB t2 image/png 0 {'0' * 64} {len(data)} 1")
        self.t.dev1.send(f"CLIPC t2 0 {b64(data)}")
        self.assertIsNone(self.t.dev2.expect("SETB ", timeout=1.5))

    def test_lock_state_is_reported(self):
        self.t.dev1.send("LOCK 1")
        self.assertTrue(wait_until(lambda: self.t.api("GET", "/api/status")["nodes"]["dev1"]["locked"], timeout=5))
        self.t.dev1.send("LOCK 0")
        self.assertTrue(wait_until(lambda: not self.t.api("GET", "/api/status")["nodes"]["dev1"]["locked"], timeout=5))

    def test_copy_again_from_activity_resends_from_this_pc(self):
        text = f"copy again {time.time()}"
        self.t.dev1.send_clip(text)
        self.assertIsNotNone(self.t.dev2.expect("SET "))
        ev = wait_until(lambda: next((e for e in self.t.activity() if e.get("preview") == text), None))
        self.assertTrue(ev["has_text"])
        time.sleep(0.4)
        self.t.dev1.drain()
        self.t.api("POST", f"/api/activity/{ev['id']}/copy", {})
        self.assertEqual(self.t.dev1.expect(f"SET {b64(text.encode())}"), f"SET {b64(text.encode())}")


if __name__ == "__main__":
    unittest.main()
