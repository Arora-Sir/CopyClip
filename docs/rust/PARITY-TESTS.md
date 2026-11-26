# Parity tests

Python is the oracle. The Rust hub ships only when every row below passes against it. A row is one of three kinds:

- **black-box**: `tools/run_tests.py --blackbox "<command>"` drives the daemon from outside, so the same suite judges both builds
- **vector**: a JSON table in `tests/vectors/`, generated from Python by `tools/gen_vectors.py` and replayed by Python (`tests/unit/test_vectors.py`) and by `cargo test`
- **internal**: a Python unit test whose idea is ported into a Rust unit test, because it reaches inside the implementation

## Matrix

| Behaviour | Pinned by | Kind | Rust test |
| --- | --- | --- | --- |
| HMAC seal, open, replay and challenge | `framing.json` | vector | `copyclip-core` `proto::tests::vectors` |
| Lenient base64 | `wire.json` `b64_lenient` | vector | `copyclip-core` `b64::tests::vectors` |
| ClipBridge inbound lines and outbound SET | `wire.json` | vector | `copyclip-core` `proto::tests::wire_vectors` |
| Content hash and `char_len` | `identity.json` | vector | `copyclip-core` `model::tests::vectors` |
| Config validation messages and defaults | `config.json` | vector | `copyclip-core` `config::tests::vectors` |
| Activity status rules | `activity.json` | vector | `copyclip-core` `activity::tests::vectors` |
| Log folding | `logfold.json` | vector | `copyclip` `logging::tests::vectors` |
| Control API auth, headers, errors, routes | `tests/blackbox/test_api.py` | black-box | same suite |
| Push handshake, PUSH and STREAM | `tests/blackbox/test_push.py` | black-box | same suite |
| TCP device protocol, routing, dedup, sensitive skip, chunked images, LOCK, Copy again | `tests/blackbox/test_device.py` | black-box | same suite |
| Fuzzed API and push input | `tests/blackbox/test_fuzz.py` | black-box | same suite |
| Hub routing rules, domains, outbox, baseline | `test_hub.py`, `test_storage.py`, `test_resaved_image.py` | internal | `copyclip-core` `hub::tests` |
| Dedup TTL and re-copy | `test_dedup.py` | internal | `copyclip-core` `dedup::tests` |
| Policy | `test_models_policy.py` | internal | `copyclip-core` `policy::tests` |
| Clipboard read retry | `test_winclip_read_retry.py` | internal | `copyclip-platform` `clipboard::tests` (fake user32 seam) |
| Real clipboard, images, sensitive markers | `tests/test_core.py`, `test_imaging.py`, `test_sensitive_sync.py` | system | `copyclip-platform` ignored tests, run with the production daemon stopped |
| Device end to end | `tests/test_e2e.py`, `test_three_device.py` with `COPYCLIP_DAEMON_CMD` | device | same scripts |

## Intentional differences

- The window opens in a Tauri WebView2 window instead of a Chromium app window. Browser discovery, profile rotation and BUG-025 do not exist in Rust.
- `seq` in HMAC frames accepts ASCII digits only (PROTOCOL.md).
- The Tk dashboard (`--legacy-ui`) is not ported.
- On connect Rust sends one CONF with the key, where Python first sends one with defaults (PROTOCOL.md, session start).
- Node events are queued to a router thread. A push or Copy again therefore returns before routing finishes, and tests wait for the routed line instead of assuming it arrived with the reply.

## Status

- 2026-11-26: the Rust headless build passes the black-box tier, 34 of 34, the same suite Python passes. Every vector file replays green in `cargo test`. Device, system and soak rows are not run yet.

## Device test rules

- Run on a leased fleet AVD first, then on the S24 and the Tab only after the owner says yes.
- Read back `ro.product.model`, pin one serial, check the foreground app, never touch the Galaxy Watch.
- Stop the Python tray and pause its AutoHotkey restart entry before a Rust device run, and restore the original laptop clipboard afterwards.
- Check `/api/activity` for a quiet minute before any live clipboard test (lesson of 2026-11-25).

## Exit criteria

Every vector and black-box row green against the exe, the system tier green with the daemon stopped, one device end-to-end run green on the AVD and on both Samsung devices, and `BASELINE.md` filled for the exe.
