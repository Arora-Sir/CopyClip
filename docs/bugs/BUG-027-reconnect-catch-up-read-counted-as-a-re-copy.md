# BUG-027: The clip a device re-reports after a reconnect was treated as a fresh re-copy

## Status
FIXED IN CODE with unit tests on 2026-11-27, in the Python hub and in the Rust port. **OPEN until a live reconnect on the phone or tablet shows no bounce.**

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

## Tests
- `tests/unit/test_hub.py` `ReconnectRecopyTests`: the reconnect report of a held clip is not pushed back, the descriptor of a held clip fetches nothing, a clip copied while away still applies, a real re-copy after the catch-up read still refreshes, and a re-copy 60 s after a reconnect with no report still refreshes. The first two fail without the fix.
- `rust/crates/copyclip-core/src/hub/tests.rs`: the first four of the same cases. With `RECONNECT_CATCHUP_S` set to 0 the three catch-up cases fail.

## Open points
- If a device never reports after a reconnect, the first real re-copy within 10 s is not treated as a re-copy. The clip is already on every node in that case, so nothing is lost.
- Live check pending: a reconnect with a newer clip on the laptop, on the phone or the tablet.
