"""Control API contract: binding, auth, headers, errors and the main routes. Black-box only."""

import unittest

from tests.blackbox.harness import target


class ApiTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.t = target()

    def test_status_shape(self):
        s = self.t.api("GET", "/api/status")
        for key in ("paused", "nodes", "domains", "outbox", "stats", "version", "pid", "uptime_s", "nav", "server_time"):
            self.assertIn(key, s)
        self.assertEqual(set(s["nodes"]), {"laptop", "dev1", "dev2"})
        self.assertEqual(s["nodes"]["laptop"]["kind"], "this-pc")
        self.assertTrue(s["nodes"]["dev1"]["available"])
        self.assertEqual(s["nodes"]["dev1"]["transport"], "tcp")

    def test_installer_download_refuses_anything_but_a_version_tag(self):
        # NOTE: A valid tag would open a browser, so only refusals are driven here.
        for tag in ("", "4.0.0", "v4.0.0/../x", "v4.0.0?x=1", "https://evil.example/a.exe", "v4.0.0-Alpha.1"):
            status, body, _ = self.t.request("POST", "/api/releases/installer", body={"tag": tag})
            self.assertEqual(status, 400, tag)

    def test_api_needs_the_token(self):
        for token in (None, "", "wrong-token"):
            status, body, _ = self.t.request("GET", "/api/status", token=token)
            self.assertEqual(status, 401, token)
            self.assertEqual(body["error"], "unauthorised")

    def test_host_header_must_be_loopback(self):
        status, body, _ = self.t.request("GET", "/api/status", headers={"Host": "evil.example:80"})
        self.assertEqual((status, body["error"]), (403, "bad host"))

    def test_security_headers(self):
        _, _, headers = self.t.request("GET", "/api/status")
        self.assertEqual(headers.get("Cache-Control"), "no-store")
        self.assertEqual(headers.get("X-Content-Type-Options"), "nosniff")
        self.assertIn("frame-ancestors 'none'", headers.get("Content-Security-Policy", ""))

    def test_launch_url_sets_the_cookie_and_cookie_auth_works(self):
        status, body, headers = self.t.request("GET", f"/?t={self.t.token}", token=None)
        self.assertEqual(status, 200)
        cookie = headers.get("Set-Cookie", "")
        self.assertIn("cc_token=", cookie)
        self.assertIn("HttpOnly", cookie)
        self.assertIn("SameSite=Strict", cookie)
        status, _, _ = self.t.request("GET", "/api/status", token=None, headers={"Cookie": f"cc_token={self.t.token}"})
        self.assertEqual(status, 200)

    def test_bad_launch_token_is_refused(self):
        status, _, _ = self.t.request("GET", "/?t=nope", token=None)
        self.assertEqual(status, 403)

    def test_cookie_writes_need_origin_and_json(self):
        cookie = {"Cookie": f"cc_token={self.t.token}"}
        status, _, _ = self.t.request("POST", "/api/ping", {}, token=None, headers=cookie)
        self.assertEqual(status, 401)
        hdrs = dict(cookie, Origin=self.t.base)
        status, _, _ = self.t.request("POST", "/api/ping", {}, token=None, headers=hdrs)
        self.assertEqual(status, 200)

    def test_static_files_and_unknown_paths(self):
        for path in ("/app.js", "/app.css"):
            status, _, _ = self.t.request("GET", path, token=None)
            self.assertEqual(status, 200, path)
        for path in ("/../config.json", "/config.json", "/api/nope", "/nope"):
            status, _, _ = self.t.request("GET", path)
            self.assertEqual(status, 404, path)

    def test_config_round_trip_and_validation(self):
        cfg = self.t.api("GET", "/api/config")
        self.assertIn("restart_keys", cfg)
        self.assertEqual(cfg["config"]["push_port"], self.t.push_port)
        res = self.t.api("PUT", "/api/config", {"max_chars": 123456})
        self.assertEqual(res["applied"], ["max_chars"])
        self.assertEqual(self.t.api("GET", "/api/config")["config"]["max_chars"], 123456)
        status, body, _ = self.t.request("PUT", "/api/config", {"max_chars": 0})
        self.assertEqual(status, 422)
        self.assertIn("max_chars must be between 1 and 5e+07 (got 0)", body["problems"])
        res = self.t.api("PUT", "/api/config", {"max_chars": 800000})
        self.assertTrue(res["saved"])

    def test_body_must_be_a_json_object(self):
        status, body, _ = self.t.request("POST", "/api/pause", raw=b"[1, 2]", headers={"Content-Type": "application/json"})
        self.assertEqual(status, 400)
        status, body, _ = self.t.request("POST", "/api/pause", raw=b"{not json", headers={"Content-Type": "application/json"})
        self.assertEqual(status, 400)

    def test_pause_and_resume(self):
        res = self.t.api("POST", "/api/pause", {"paused": True, "minutes": 5})
        self.assertTrue(res["paused"])
        self.assertIsNotNone(res["paused_until"])
        self.assertTrue(self.t.api("GET", "/api/status")["paused"])
        res = self.t.api("POST", "/api/pause", {"paused": False})
        self.assertFalse(res["paused"])

    def test_device_pause_is_persisted_in_state_dir(self):
        import json
        import os
        self.t.api("POST", "/api/devices/dev2/pause", {})
        try:
            path = os.path.join(self.t.state_dir, "paused_devices.json")
            with open(path, encoding="utf-8") as fh:
                self.assertEqual(json.load(fh), ["dev2"])
            self.assertTrue(self.t.api("GET", "/api/status")["nodes"]["dev2"]["paused"])
        finally:
            self.t.api("POST", "/api/devices/dev2/resume", {})
        status, _, _ = self.t.request("POST", "/api/devices/ghost/pause", {})
        self.assertEqual(status, 404)

    def test_logs_and_activity_routes(self):
        logs = self.t.api("GET", "/api/logs?limit=50")
        self.assertIn("entries", logs)
        act = self.t.api("GET", "/api/activity?limit=5")
        self.assertIn("events", act)
        self.assertIn("total", act)

    def test_activity_retention_options_are_independent_and_opt_in(self):
        path = "/api/activity/retention"
        initial = self.t.api("GET", path)
        self.assertIsNone(initial["policy"])
        self.assertEqual(initial["recommended"], {"days": 7, "storage_mb": 256})
        for policy in ({"days": -1, "storage_mb": 256}, {"days": 7, "storage_mb": 10001}):
            self.assertIn(self.t.request("POST", path, {"policy": policy})[0], (400, 422))
        try:
            custom = {"days": 0, "storage_mb": 1500}
            status = self.t.api("POST", path, {"policy": custom})
            self.assertEqual(status["policy"], custom)
            self.assertEqual(self.t.api("GET", path)["policy"], custom)
        finally:
            self.t.api("POST", path, {"policy": None})

    def test_navigation_and_window_routes_in_headless(self):
        status, body, _ = self.t.request("POST", "/api/ui/open", {"route": "settings"})
        self.assertEqual(status, 501)
        status, _, _ = self.t.request("POST", "/api/ui/open", {"route": "nowhere"})
        self.assertEqual(status, 404)

    def test_key_info_does_not_leak_without_reveal(self):
        info = self.t.api("GET", "/api/key")
        self.assertTrue(info["exists"])
        self.assertNotIn("key", info)


if __name__ == "__main__":
    unittest.main()
