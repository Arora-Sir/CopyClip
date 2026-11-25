"""Seeded junk at the API and push ports. The daemon must keep answering afterwards. Black-box only."""

import random
import socket
import unittest

from tests.blackbox.harness import PushClient, target


class FuzzTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.t = target()

    def test_api_survives_junk_requests(self):
        rnd = random.Random(20261125)
        paths = ["/api/status", "/api/config", "/api/devices/x", "/api/activity/1/image", "/api/logs", "/api/pause",
                 "/api/devices/dev1/pause", "/" + "a" * 3000, "/api/" + "%00" * 10]
        for _ in range(120):
            method = rnd.choice(["GET", "POST", "PUT", "DELETE"])
            path = rnd.choice(paths) + rnd.choice(["", "?limit=-5", "?limit=abc", "?after=99999999999999999", "?q=%ff"])
            raw = bytes(rnd.randrange(256) for _ in range(rnd.randrange(0, 200)))
            status, _, _ = self.t.request(method, path, raw=raw if method != "GET" else None,
                                          headers={"Content-Type": rnd.choice(["application/json", "text/plain", ""])})
            self.assertLess(status, 500 if path != "/api/logs" else 600, (method, path, status))
        self.assertEqual(self.t.request("GET", "/api/status")[0], 200)

    def test_push_port_survives_garbage(self):
        rnd = random.Random(7)
        for _ in range(40):
            s = socket.create_connection(("127.0.0.1", self.t.push_port), timeout=3)
            try:
                s.recv(200)
                s.sendall(bytes(rnd.randrange(256) for _ in range(rnd.randrange(0, 600))) + b"\n")
            except OSError:
                pass
            s.close()
        c = PushClient(self.t.push_port)
        self.assertTrue(c.hub_proved_key)
        c.close()

    def test_oversized_body_is_refused(self):
        status, _, _ = self.t.request("PUT", "/api/config", raw=b"{" + b" " * (300 * 1024) + b"}",
                                      headers={"Content-Type": "application/json"})
        self.assertEqual(status, 413)
        self.assertEqual(self.t.request("GET", "/api/status")[0], 200)


if __name__ == "__main__":
    unittest.main()
