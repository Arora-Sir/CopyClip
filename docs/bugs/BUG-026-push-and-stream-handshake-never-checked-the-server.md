# BUG-026: The push and direct-stream handshakes never made the server prove it holds the key

## Status
FIXED in Python, Java and Kotlin, with unit tests, and verified live on the phone, the tablet and the Pixel. The phone and tablet were checked on 2026-11-25. The Pixel was checked on 2026-12-05 with a rebuilt app: Send Clip connected to the hub push port, the mutual handshake completed, and the hub logged a manual push of 27 characters.

## Severity
Medium (security). Clip content could reach a listener that does not hold the key. Tailscale limits who can reach the ports in the first place.

## Symptoms
Not reported from use. Found by a code read on 2026-11-24 while planning the Rust port. The docstring of `transports/push_listener.py` said the device's `RESPONSE` "proves the hub holds the key too", but the hub never answered a challenge.

## Root cause
Two channels used a one-sided handshake. The TCP tier (`transports/tcp_transport.py` against the Termux server and `BridgeServer.kt`) was already mutual, because there the dialer sends `CHALLENGE`.

- Push, device to hub. The hub (`push_listener.py`) sent both `HELLO` and `CHALLENGE`, and the device dialers (`ClipBridge.java` `tryDirectTcpStream`, `PushClient.kt`) answered both. The device proved the key twice and the hub never did. Any process listening on `push_port` at the hub address could reply `AUTH-OK` and `CHALLENGE` and then receive the next image stream or Send Clip push. A local program on port 8387 while CopyClip is stopped is enough.
- Direct stream, PC to device. The device stream server (`ClipBridge.java` `handleInboundStreamConnection`) sent both lines, and the PC dialer (`AndroidNode._try_direct_stream`) answered both. A listener on the advertised stream port at the device address received the image.

## Fix
Both channels now use the TCP tier's order. The server sends `HELLO <nonce>`, the dialer answers `AUTH <hmac>`, the server replies `AUTH-OK`, the dialer sends `CHALLENGE <nonce>` and the server must answer `RESPONSE <hmac>`. The dialer sends no clip byte until that response verifies.

- `transports/push_listener.py`: reads the dialer's `CHALLENGE` and answers `RESPONSE`. A connection that sends anything else in that place is dropped. Handshake lines get 10 s (`HANDSHAKE_TIMEOUT_S`), raised to 60 s for the transfer once the dialer is authenticated.
- `nodes/android_node.py` `_try_direct_stream`: sends `CHALLENGE`, verifies `RESPONSE`, and returns to the ADB chunk path on any failure. Handshake lines get 10 s.
- `android/ClipBridge.java`: the push dialer challenges the hub, the stream server answers the PC's challenge, and `AUTH`, `RESPONSE` and frame MACs are compared in constant time (`MessageDigest.isEqual`). Handshake lines get 10 s (`HANDSHAKE_TIMEOUT_MS`).
- `android_app/.../shizuku/PushClient.kt`: challenges the hub and checks the answer with `Framing.verifyChallenge`.

## Compatibility
There is no version negotiation, so an old and a new side never complete the handshake. Both directions fail closed.

- New hub with an old device helper does not occur in normal use, because the hub stops the old helper and pushes the new dex on every connect (43,656 bytes against 43,440 before, and the push is decided by size). If it did occur, the device's image push would wait for a challenge, the hub would drop it after 10 s, and the image would arrive over the ADB chunk path.
- Old hub with the new dex: the device reads `CHALLENGE` where it expects `RESPONSE` and gives up at once. Images then use the ADB chunk path.
- An Android app built before this fix (the Pixel's Send Clip): its push fails after the hub's 10 s limit. Rebuild and install the app.
- Text over the ADB line channel (`SET`, `CLIP`, `GET`, `DESC`) is not touched.

## Evidence
- `tests/unit/test_direct_stream.py` (new). An honest device stream server receives the image. An impostor that accepts any `AUTH` and answers the challenge without the key receives no bytes. A server on the old handshake receives no bytes, and the dialer gives up in under 5 s.
- The same file, run against the pre-fix code from `main` in a scratch folder, reproduces the bug. The old-handshake server received the sealed `STREAM` frame and the image bytes, and the honest-server test failed because the old dialer waits for the server's challenge.
- `tests/unit/test_network.py`: the hub answers the dialer's challenge with the right key, never sends its own challenge, and drops a dialer that sends a frame where `CHALLENGE` belongs.
- Unit tier: 399 tests pass (`python tools/run_tests.py`, 2026-11-25).
- `tests/test_core.py` `test_push_listener_stream` passes when run on its own. The rest of the system tier was not run, because the production daemon was running.
- `android/build_dex.ps1` builds the changed `ClipBridge.java` (43,656 bytes).
- `gradlew :app:compileDebugKotlin --offline` builds the changed `PushClient.kt`.
- Live on 2026-11-25 after the tray restart. The hub pushed the new dex to both devices on connect (`stat` reads 43,656 bytes on SM-S928B and SM-X920).
- PC to phone. A 270,448 byte PNG went over the direct stream (`direct reverse TCP stream of 270448 bytes completed in 0.62s`), and the phone saved it byte identical.
- Phone to PC and tablet to PC. A test screenshot file on each device arrived over the push listener (`direct TCP stream received (11857 bytes, sha=9edde34f2743` and `(11831 bytes, sha=bbeb9bfa6bbb`), and the laptop's screenshot backup was byte identical to the pushed file.
- Images under 128 KiB still use the ADB chunk path by design (`AndroidNode._write_image`), and that path is unchanged.

## Not verified
- A new text copied on the Pixel itself and sent through Send Clip. The 2026-12-05 check pushed text the hub already held, so the hub kept its clipboard as a baseline.
- PC to tablet over the direct stream. The hub writes to the Samsung group's representative (the phone), so the tablet's stream server was not dialled. It runs the same code as the phone's.
- Scope. The protocol adds no encryption, Tailscale provides that. A relay that sits between the real hub and the real device and forwards both sides is not covered by this fix.

## Rollback
Revert the commit and rebuild the dex. The hub pushes the old dex again on the next connect, because the size differs.
