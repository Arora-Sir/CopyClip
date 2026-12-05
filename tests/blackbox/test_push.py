"""Push listener contract, mutual since BUG-026, and routing of pushed clips. Black-box only."""

import base64
import hashlib
import socket
import time
import unittest

from tests.blackbox.harness import PushClient, target, wait_until


def b64(text: str) -> str:
    return base64.b64encode(text.encode()).decode()


class PushTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.t = target()

    def test_hub_proves_the_key(self):
        c = PushClient(self.t.push_port)
        self.assertEqual(c.auth_reply, "AUTH-OK")
        self.assertTrue(c.hub_proved_key)
        c.close()

    def test_wrong_key_is_refused(self):
        c = PushClient(self.t.push_port, key=b"z" * 64)
        self.assertEqual(c.auth_reply, "AUTH-FAIL")
        c.close()

    def test_hub_waits_for_the_dialers_challenge(self):
        c = PushClient(self.t.push_port, challenge=False)
        c.sock.settimeout(0.7)
        with self.assertRaises(socket.timeout):
            c.f.readline()
        c.close()

    def test_pushed_text_reaches_the_other_device(self):
        text = f"blackbox push {time.time()}"
        self.t.dev1.drain()
        c = PushClient(self.t.push_port)
        c.frame(f"PUSH dev2 text/plain 0 {b64(text)}")
        self.assertEqual(c.reply(), "PUSH-OK")
        c.close()
        line = self.t.dev1.expect(f"SET {b64(text)}")
        self.assertEqual(line, f"SET {b64(text)}")
        ev = wait_until(lambda: next((e for e in self.t.activity() if e.get("preview") == text), None))
        self.assertEqual(ev["origin"], "dev2")
        self.assertEqual(ev["status"], "delivered")
        self.assertEqual({x["node"] for x in ev["targets"]}, {"laptop", "dev1"})

    def test_push_failures(self):
        cases = [("PUSH dev2", "PUSH-FAIL malformed"), ("PUSH dev2 text/plain 0 abcde", "PUSH-FAIL undecodable"),
                 ("PUSH laptop text/plain 0 aGk=", "PUSH-FAIL reserved_name"), ("NOPE x y z w", "PUSH-FAIL malformed")]
        for frame, expected in cases:
            with self.subTest(frame=frame):
                c = PushClient(self.t.push_port)
                c.frame(frame)
                self.assertEqual(c.reply(), expected)
                c.close()

    def test_replay_and_foreign_mac_are_dropped(self):
        for kwargs in ({"seq": 0}, {"key": b"z" * 64}):
            c = PushClient(self.t.push_port)
            c.frame("PUSH dev2 text/plain 0 aGk=", **kwargs)
            self.assertEqual(c.reply(), "")
            c.close()

    def test_stream_image_reaches_the_other_device(self):
        data = bytes(range(256)) * 40
        sha = hashlib.sha256(data).hexdigest()
        self.t.dev1.drain()
        c = PushClient(self.t.push_port)
        c.frame(f"STREAM dev2 image/png 0 {sha} {len(data)}")
        c.f.write(data)
        self.assertEqual(c.reply(), "STREAM-OK")
        c.close()
        header = self.t.dev1.expect("SETB ", timeout=10)
        self.assertIsNotNone(header)
        self.assertEqual(header.split(" ")[3], sha)

    def test_stream_failures(self):
        data = b"x" * 20
        c = PushClient(self.t.push_port)
        c.frame("STREAM dev2 image/png 0 " + "0" * 64 + f" {len(data)}")
        c.f.write(data)
        self.assertEqual(c.reply(), "STREAM-FAIL sha_mismatch")
        c.close()
        c = PushClient(self.t.push_port)
        c.frame("STREAM dev2 image/png 0 " + "a" * 64 + " notanumber")
        self.assertEqual(c.reply(), "STREAM-FAIL bad_length")
        c.close()
        c = PushClient(self.t.push_port)
        c.frame("STREAM laptop image/png 0 " + "a" * 64 + " 5")
        self.assertEqual(c.reply(), "STREAM-FAIL reserved_name")
        c.close()
        c = PushClient(self.t.push_port)
        c.frame("STREAM dev2 image/png 0 " + "a" * 64 + " 999999999999")
        self.assertEqual(c.reply(), "STREAM-FAIL oversize")
        c.close()


if __name__ == "__main__":
    unittest.main()
