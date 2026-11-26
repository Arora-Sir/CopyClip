# CopyClip in Rust

The Windows hub rewritten in Rust, with a Tauri 2 window that hosts the existing HTML UI. Python stays in production until every row of [docs/rust/PARITY-TESTS.md](../docs/rust/PARITY-TESTS.md) passes. Decisions are in [docs/adr/](../docs/adr/).

## Layout

| Crate | Holds |
| --- | --- |
| `crates/copyclip-core` | Models, lenient base64, HMAC framing and handshake, the ClipBridge line grammar, config with Python-identical messages, policy, dedup, outbox, baseline, activity, image headers, sync domains, log folding and the hub. No platform code |
| `crates/copyclip-platform` | The Windows clipboard with every retry from QUIRKS.md, the WIC decoder and deterministic PNG encoder, the single-instance mutex, shell, registry, job objects, the folder picker |
| `app` | The `copyclip` binary: logging, adb and TCP transports, the Android node, this PC's node, the push listener, the control API, the tray and windows (Tauri), and the supervisor |

## Processes

```text
CopyClip.exe                    supervisor: restarts the worker after a crash, kill-on-close job object
  CopyClip.exe --worker         hub threads, push listener, control API, tray and windows on the main thread
CopyClip.exe --headless ...     no tray or window, stopped with POST /api/quit. Used by the black-box tier
CopyClip.exe --status           report from the running daemon
```

## Flags

`--config FILE` (default `%LOCALAPPDATA%\CopyClip\config.json`), `--logs-dir DIR` (default beside the config), `--instance NAME` (separate mutex, for tests), `--headless`, `--no-clipboard` (in-memory clipboard), `--replace`, `--open-ui`, `--log-level LEVEL`, `--status`, `--version`. Relative paths in the config (`dex`, `key_file`, `state_dir`) resolve against the config's folder.

## Build and test

```powershell
cd rust
cargo build
cargo test
cargo clippy --all-targets
python ..\tools\run_tests.py --blackbox "<full path>\rust\target\debug\copyclip.exe"
```

The real-clipboard tests are ignored by default because they overwrite the clipboard. Run them only with CopyClip stopped: `cargo test -p copyclip-platform -- --ignored --test-threads=1`.

## Running beside the Python tray

The worker takes the same mutex as the Python tray, so it refuses to start while Python runs. That is deliberate. For a side-by-side check use the black-box tier, or `--instance` with a separate config, state folder and push port, and `--no-clipboard` so the two never fight over the Windows clipboard. A development build never writes the HKCU Run value, so it cannot replace the Python tray's autostart.

## Differences from Python

- Node events go through one router thread, so a device pump never waits on the route lock.
- On connect the device gets one full CONF, where Python sends a default one first.
- HMAC sequence numbers accept ASCII digits only.
- The window is a Tauri WebView2 window with Mica, not a Chromium app window, so BUG-025 cannot happen.
- The supervisor restarts a crashed worker in about half a second.

## Crates

`serde_json`, `sha2`, `hmac`, `base64`, `fancy-regex` (the denylist uses Python regex syntax), `regex`, `log`, `getrandom`, `thiserror`, `chrono`, `flate2`, `crc32fast`, `tiny_http`, `windows`, `windows-sys` and `tauri`. Each meets [ADR 0002](../docs/adr/0002-dependency-rule.md).
