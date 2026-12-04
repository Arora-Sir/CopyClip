# BUG-027: The clip a device re-reports after a reconnect was treated as a fresh re-copy

## Status
**FIXED**, confirmed in real use on 2026-12-04. The first fix (2026-11-27) was too narrow, so it was widened on 2026-11-29 (second fix below) and deployed on 2026-12-03. The logs since that deploy show no re-copy after a reconnect or an unlock (see "Live result of the second fix").

## Severity
Medium. A newer clip on the laptop (or on another device) could be replaced by an older one without anyone copying anything.

## Symptoms
Seen in a live Rust parity run on the S24 on 2026-11-26. The PC copied an image while the phone's adb channel was reconnecting. Right after the image reached the phone, the log showed `[phone] local re-copy of <hash>; refreshing mesh` and `phone -> laptop: 40 chars`, and an older text replaced the image on the PC clipboard. The Python logs show the same pattern after 101 of 929 reconnects (a re-copy line for the same device within 11 lines of `reconnected; catching up`).

## Root cause
`Hub.on_node_connected` asks a reconnecting device for its current clip (`request_refresh`), because re-reading the one clip a device holds is the whole catch-up. That answer goes through the normal `on_clip` (or `on_descriptor`) path. There `RecentClips.is_recopy` returns true when the device already holds the clip and announces it again more than 0.3 s later, which is exactly the shape of a catch-up read of a clip the hub delivered earlier. The hub then called `prepare_for_redelivery` and pushed the clip to every other node, as if the user had copied it again on the device.

## Fix
On a reconnect (not the first connect, which already has its own baseline rule), the hub records a deadline `RECONNECT_CATCHUP_S` (10 s) for that device. The device's first report before the deadline skips the re-copy check, in both `on_clip` and the known-hash branch of `on_descriptor`, and the deadline is consumed by that report. A clip the device holds is then only marked as delivered, so nothing is pushed. A clip copied on the device while it was away has a new hash, so it still syncs. A real re-copy after the catch-up read, or any report after the 10 s window, behaves as before.

- `core/hub.py`: `RECONNECT_CATCHUP_S`, `Hub._catchup_until`, set in `on_node_connected`, consumed in `on_clip` and `on_descriptor`.
- `rust/crates/copyclip-core/src/hub.rs` on `feat/rust-hub`: the same rule in `RouteState.catchup_until`.

## Live result of the first fix (2026-11-27 09:23 to 2026-11-29 16:00)
133 reconnects (94 tablet, 39 phone), 3 still followed by a re-copy of the same device within 11 log lines, against 101 of 929 before the fix (about 2 percent, from 11). All three were on the phone:
- 2026-11-28 11:38: the phone reconnected locked. It re-reported its clip 4 s after unlock, 26 s after the reconnect, outside the window.
- 2026-11-29 13:12: the catch-up read was a clip copied while away (synced correctly, and it consumed the window), then the same clip was reported again 1 s later and counted as a re-copy. Harmless, it re-sent the same text.
- 2026-11-29 16:00: the first report consumed the window silently, a second report of the same clip 3 s later counted as a re-copy and went to the laptop.

## Second fix (2026-11-29)
The window is no longer consumed by the first report. For `RECONNECT_CATCHUP_S` (10 s) after a reconnect, no report from that device counts as a re-copy, however many arrive. An unlock opens the same window, because an unlocked phone re-reports the clip it held while locked. The unlock path sets the deadline without the route lock, because lock changes arrive on the device's reader thread, which must never wait for that lock while the hub may be holding it for that device's ACK. A single dict assignment is atomic under the GIL. Expired entries stay in the dict (one per device), so a concurrent unlock can never lose its new deadline.

## Tests
- `tests/unit/test_hub.py` `ReconnectRecopyTests`: the reconnect report of a held clip is not pushed back, the descriptor of a held clip fetches nothing, a clip copied while away still applies, a real re-copy after the window still refreshes, a re-copy 60 s after a reconnect with no report still refreshes. Three cases from the live log were added with the second fix: a second report inside the window is not pushed back, a new clip and its duplicate report sync once, and a report after unlock is not pushed back. Those three fail on the first fix.
- `rust/crates/copyclip-core/src/hub/tests.rs` on `feat/rust-hub`: the same rules.

## Live result of the second fix (2026-12-03 00:00 to 2026-12-04 21:54)
11 reconnects and 52 unlocks, none followed within 11 log lines by a re-copy of the same device, and no "local re-copy" line at all in the window. Before any fix the same count was 101 of 929 reconnects, after the first fix 3 of 133.

## Known limit
- A deliberate re-copy within 10 s of a reconnect or an unlock is not refreshed. The clip is already on every node in that case, so nothing is lost.
