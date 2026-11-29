import os
import tempfile
import unittest
from unittest import mock

from tests.fakes import FakeClock, FakeNode
from core.hub import Hub
from core.models import ClipDescriptor, ClipPayload, WriteResult
from core.outbox import Outbox
from core.policy import Policy
from domains.sync_domain import SyncDomain


def make_hub(tmp, nodes=None, domains=None, **policy):
    nodes = nodes or [FakeNode("laptop"), FakeNode("phone"), FakeNode("pixel")]
    hub = Hub(nodes=nodes, domains=domains or [], policy=Policy(**policy),
              outbox=Outbox(os.path.join(tmp, "outbox.json")))
    return hub, {n.name: n for n in nodes}


class HubBase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)


class RoutingTests(HubBase):
    def test_laptop_clip_reaches_all_devices_not_back_to_itself(self):
        hub, n = make_hub(self.tmp.name)
        hub.on_clip(ClipPayload.from_text("hello", "laptop"))
        self.assertEqual(len(n["phone"].writes), 1)
        self.assertEqual(len(n["pixel"].writes), 1)
        self.assertEqual(n["laptop"].writes, [])
        self.assertEqual(hub.stats["delivered"], 2)

    def test_echo_is_not_redelivered(self):
        hub, n = make_hub(self.tmp.name)
        hub.on_clip(ClipPayload.from_text("hello", "laptop"))
        hub.on_clip(ClipPayload.from_text("hello", "phone"))  # echo from the device
        self.assertEqual(len(n["phone"].writes), 1)
        self.assertEqual(len(n["laptop"].writes), 0)

    def test_phone_clip_goes_to_laptop_and_pixel(self):
        hub, n = make_hub(self.tmp.name)
        hub.on_clip(ClipPayload.from_text("from phone", "phone"))
        self.assertEqual(len(n["laptop"].writes), 1)
        self.assertEqual(len(n["pixel"].writes), 1)
        self.assertEqual(n["phone"].writes, [])

    def test_policy_rejection_counts_skipped(self):
        hub, n = make_hub(self.tmp.name, max_chars=3)
        hub.on_clip(ClipPayload.from_text("too long", "laptop"))
        self.assertEqual(hub.stats["skipped"], 1)
        self.assertEqual(n["phone"].writes, [])

    def test_unavailable_target_is_queued_then_drained(self):
        hub, n = make_hub(self.tmp.name)
        n["pixel"].result = WriteResult.UNAVAILABLE
        hub.on_clip(ClipPayload.from_text("x", "laptop"))
        self.assertEqual(hub.outbox.keys(), ["node:pixel"])
        n["pixel"].result = WriteResult.OK
        hub._drain_outbox()
        self.assertTrue(hub.outbox.is_empty())

    def test_failed_write_is_queued_for_retry(self):
        hub, n = make_hub(self.tmp.name)
        n["phone"].result = WriteResult.FAILED
        hub.on_clip(ClipPayload.from_text("x", "laptop"))
        self.assertIn("node:phone", hub.outbox.keys())

    def test_deferred_counts_as_delivered(self):
        hub, n = make_hub(self.tmp.name)
        n["phone"].result = WriteResult.DEFERRED
        hub.on_clip(ClipPayload.from_text("x", "laptop"))
        self.assertTrue(hub.outbox.is_empty())

    def test_rejected_write_is_not_queued(self):
        hub, n = make_hub(self.tmp.name)
        n["phone"].result = WriteResult.REJECTED
        hub.on_clip(ClipPayload.from_text("x", "laptop"))
        self.assertNotIn("node:phone", hub.outbox.keys())

    def test_domain_gets_exactly_one_write(self):
        phone, tab = FakeNode("phone"), FakeNode("tab")
        dom = SyncDomain("samsung", [phone, tab])
        hub, _ = make_hub(self.tmp.name, nodes=[FakeNode("laptop"), phone, tab], domains=[dom])
        hub.on_clip(ClipPayload.from_text("x", "laptop"))
        self.assertEqual(len(phone.writes) + len(tab.writes), 1)

    def test_clip_originating_inside_domain_not_written_back_to_it(self):
        phone, tab, laptop = FakeNode("phone"), FakeNode("tab"), FakeNode("laptop")
        dom = SyncDomain("samsung", [phone, tab])
        hub, _ = make_hub(self.tmp.name, nodes=[laptop, phone, tab], domains=[dom])
        hub.on_clip(ClipPayload.from_text("x", "phone"))
        self.assertEqual(phone.writes + tab.writes, [])
        self.assertEqual(len(laptop.writes), 1)

    def test_camera_photo_only_goes_to_laptop(self):
        hub, n = make_hub(self.tmp.name)
        hub.on_clip(ClipPayload(mime="image/jpeg", data=b"x", origin="phone", is_camera=True))
        self.assertEqual(len(n["laptop"].writes), 1)
        self.assertEqual(n["pixel"].writes, [])


class PauseTests(HubBase):
    def test_global_pause_drops_inbound(self):
        hub, n = make_hub(self.tmp.name)
        hub.paused = True
        hub.on_clip(ClipPayload.from_text("x", "laptop"))
        self.assertEqual(n["phone"].writes, [])

    def test_pause_one_device_skips_it_only(self):
        hub, n = make_hub(self.tmp.name)
        hub.pause_device("pixel")
        hub.on_clip(ClipPayload.from_text("x", "laptop"))
        self.assertEqual(n["pixel"].writes, [])
        self.assertEqual(len(n["phone"].writes), 1)
        hub.resume_device("pixel")
        self.assertFalse(hub.is_device_paused("pixel"))

    def test_paused_source_device_is_ignored(self):
        hub, n = make_hub(self.tmp.name)
        hub.pause_device("phone")
        hub.on_clip(ClipPayload.from_text("x", "phone"))
        self.assertEqual(n["laptop"].writes, [])

    def test_status_shape(self):
        hub, _ = make_hub(self.tmp.name)
        hub.pause_device("pixel")
        s = hub.status()
        self.assertEqual(set(s["nodes"]), {"laptop", "phone", "pixel"})
        self.assertTrue(s["nodes"]["pixel"]["paused"])
        self.assertFalse(s["nodes"]["phone"]["paused"])
        self.assertEqual(s["paused_devices"], ["pixel"])
        self.assertEqual(s["outbox"], [])
        self.assertEqual(set(s["stats"]), {"observed", "delivered", "skipped", "queued"})

    def test_paused_device_keeps_its_outbox_entry(self):
        # Regression: draining used to clear the entry of a paused device and lose the clip.
        hub, n = make_hub(self.tmp.name)
        n["pixel"].result = WriteResult.UNAVAILABLE
        hub.on_clip(ClipPayload.from_text("x", "laptop"))
        hub.pause_device("pixel")
        hub._drain_outbox()
        self.assertEqual(hub.outbox.keys(), ["node:pixel"])


class ReloadConfigTests(HubBase):
    def test_applies_policy_keys(self):
        hub, _ = make_hub(self.tmp.name)
        hub.reload_config({"allow_images": True, "max_chars": 10, "max_image_bytes": 99,
                           "allow_sensitive": True, "allow_recopy": False,
                           "direct_password_sync": True})
        self.assertTrue(hub.policy.allow_images)
        self.assertEqual(hub.policy.max_chars, 10)
        self.assertEqual(hub.policy.max_image_bytes, 99)
        self.assertTrue(hub.policy.allow_sensitive)
        self.assertFalse(hub.allow_recopy)
        self.assertTrue(hub.direct_password_sync)

    def test_disabling_sensitive_drops_queued_sensitive_clips(self):
        hub, n = make_hub(self.tmp.name, allow_sensitive=True)
        n["pixel"].result = WriteResult.UNAVAILABLE
        hub.on_clip(ClipPayload.from_text("123456", "laptop", sensitive=True))
        self.assertFalse(hub.outbox.is_empty())
        hub.reload_config({"allow_sensitive": False})
        self.assertTrue(hub.outbox.is_empty())

    def test_empty_reload_keeps_startup_defaults(self):
        # Regression: reload used to default allow_images=True and a 24 MB cap.
        hub, _ = make_hub(self.tmp.name)
        before = (hub.policy.allow_images, hub.policy.max_image_bytes)
        hub.reload_config({})
        self.assertEqual((hub.policy.allow_images, hub.policy.max_image_bytes), before)


class ReconnectRecopyTests(HubBase):
    """F-1: the clip a device re-reports right after a reconnect is a catch-up read, not the user copying it again."""

    def setUp(self):
        super().setUp()
        self.clock = FakeClock()
        patcher = mock.patch("time.time", self.clock)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.hub, self.n = make_hub(self.tmp.name, nodes=[FakeNode("laptop"), FakeNode("phone")])
        self.hub.on_node_connected(self.n["phone"])
        self.hub.on_clip(ClipPayload.from_text("baseline", "phone"))
        self.hub.on_clip(ClipPayload.from_text("older text", "laptop"))
        self.clock.advance(5)
        self.n["laptop"].writes.clear()

    def test_reconnect_report_of_a_held_clip_is_not_pushed_back(self):
        self.hub.on_node_connected(self.n["phone"])
        self.clock.advance(1)
        self.hub.on_clip(ClipPayload.from_text("older text", "phone"))
        self.assertEqual(self.n["laptop"].writes, [])

    def test_reconnect_announcement_of_a_held_clip_fetches_nothing(self):
        held = ClipPayload.from_text("older text", "phone")
        desc = ClipDescriptor(node="phone", mime="text/plain", sha256=held.sha256, sensitive=False, char_len=len("older text"))
        self.hub.on_node_connected(self.n["phone"])
        before = self.n["phone"].refreshes
        self.clock.advance(1)
        self.hub.on_descriptor(desc)
        self.assertEqual((self.n["phone"].refreshes, self.n["laptop"].writes), (before, []))

    def test_new_clip_copied_while_away_still_applies(self):
        self.hub.on_node_connected(self.n["phone"])
        self.hub.on_clip(ClipPayload.from_text("copied while away", "phone"))
        self.assertEqual([p.text for p in self.n["laptop"].writes], ["copied while away"])

    def test_real_recopy_after_the_catch_up_window_still_refreshes(self):
        self.hub.on_node_connected(self.n["phone"])
        self.hub.on_clip(ClipPayload.from_text("older text", "phone"))
        self.clock.advance(11)
        self.hub.on_clip(ClipPayload.from_text("older text", "phone"))
        self.assertEqual([p.text for p in self.n["laptop"].writes], ["older text"])

    def test_a_second_report_inside_the_window_is_not_pushed_back(self):
        # Live 2026-11-29 16:00: the catch-up read arrived twice, 3 s apart.
        self.hub.on_node_connected(self.n["phone"])
        self.hub.on_clip(ClipPayload.from_text("older text", "phone"))
        self.clock.advance(3)
        self.hub.on_clip(ClipPayload.from_text("older text", "phone"))
        self.assertEqual(self.n["laptop"].writes, [])

    def test_a_new_clip_then_its_duplicate_report_syncs_once(self):
        # Live 2026-11-29 13:12: a clip copied while away, reported twice within a second.
        self.hub.on_node_connected(self.n["phone"])
        self.hub.on_clip(ClipPayload.from_text("copied while away", "phone"))
        self.clock.advance(1)
        self.hub.on_clip(ClipPayload.from_text("copied while away", "phone"))
        self.assertEqual([p.text for p in self.n["laptop"].writes], ["copied while away"])

    def test_report_after_unlock_of_a_held_clip_is_not_pushed_back(self):
        # Live 2026-11-28 11:38: the phone reconnected locked and re-reported its clip 4 s after unlock, 26 s after the reconnect.
        self.hub.on_node_connected(self.n["phone"])
        self.clock.advance(22)
        self.hub.on_node_unlocked(self.n["phone"], False)
        self.clock.advance(4)
        self.hub.on_clip(ClipPayload.from_text("older text", "phone"))
        self.assertEqual(self.n["laptop"].writes, [])

    def test_recopy_long_after_a_reconnect_with_no_report_still_refreshes(self):
        self.hub.on_node_connected(self.n["phone"])
        self.clock.advance(60)
        self.hub.on_clip(ClipPayload.from_text("older text", "phone"))
        self.assertEqual([p.text for p in self.n["laptop"].writes], ["older text"])


if __name__ == "__main__":
    unittest.main()
