# Runtime: processes, start-up, files and threads

How the daemon runs: a Rust hub with a Tauri 2 window. The Python hub was removed and is kept at the git tag `archive/python-hub-final`. Decisions are in `docs/adr/`.

## Processes

```text
CopyClip.exe                  supervisor, no window runtime, holds Local\CopyClipSupervisor, owns a kill-on-close job object
  CopyClip.exe --worker       hub, nodes, push listener and control API on std threads, tray and windows on the main thread
    adb.exe -s <serial> shell -T ...   one per connected Android device, the ClipBridge line channel
    msedgewebview2.exe        only while a window is open
```

The worker holds `Local\CopyClipDaemonSingleton`, so two hubs can never run together.

## Entry points and flags

| Command | Purpose |
| --- | --- |
| `CopyClip.exe` | Normal run: the supervisor starts the worker, with the tray icon |
| `--replace` | Stop the running instance and take over |
| `--open-ui` | Open the window after start |
| `--config <file>`, `--logs-dir <dir>` | Run on another config and log folder |
| `--headless --no-clipboard --instance <name>` | No tray, window or autostart change, an in-memory clipboard and a separate mutex. Used by `tools/run_tests.py --blackbox` |
| `--headless --replace` | Console daemon that takes over from the running app. The device tests use it through `COPYCLIP_DAEMON_CMD` |
| `--log-level <level>` | Override the configured level |
| `--status` | Report from the running daemon's API |
| `--import <folder>` | Copy config, key and state from an older install |
| `--worker` | Internal, set by the supervisor |

## Start-up order (`daemon.rs`)

1. Parse flags. Load and validate config. Problems show a message box (stderr in headless) and exit with code 2.
2. Set up logging into the logs folder.
3. Take the single-instance mutex. Already running: exit 0 quietly, or take over with `--replace`.
4. Crash diagnostics: write `state/running.marker`, warn when the previous run left it behind (unless this start replaced it), open `logs/crash.log`.
5. Register or remove the HKCU Run value `CopyClip` from `autostart` (skipped in headless).
6. Build the hub: the laptop node, one Android node per enabled device, domains, policy, outbox, dedup, baseline store.
7. Start the hub (every node starts its own supervisor thread), then the push listener.
8. Start the control API and write `state/control.json`.
9. Run the tray message loop, or wait for `/api/quit` in headless.
10. On exit: stop the API, delete `control.json`, stop the push listener and the hub, release the mutex, remove `running.marker`. A Windows shutdown, restart or sign-out exits from inside the tray loop, so the same steps run in its Exit event (BUG-036).

## Restart, quit and autostart

- Restart (`/api/restart`) starts a new daemon with the same flags plus `--replace` (and `--open-ui` outside headless). The new one terminates the old one and opens the window. Measured at about 2 s from click to window on 2026-11-19.
- Quit (`/api/quit`, tray Quit) destroys the tray window, which ends the message loop and runs the exit steps.
- Autostart is the HKCU Run value `CopyClip`, written by the Tauri autostart plugin when Settings turns it on.
- The maintainer's AutoHotkey fleet also restarts the tray when it is missing. Its guard must keep checking for a healthy instance before starting one, because a restart while sync was healthy caused BUG-008. The AHK scripts live outside this repository.

## Configuration

`%LOCALAPPDATA%\CopyClip\config.json`. Unknown keys and keys starting with `_` are preserved on save. Saves are atomic (temp file in the same folder, fsync, replace). Validation messages are pinned in `tests/vectors/config.json`. Relative paths (`dex`, `key_file`, `state_dir`) resolve against the install folder.

| Key | Default | Range or values | Live reload |
| --- | --- | --- | --- |
| `devices` | `[]` | List of `{name, device, transport, enabled, label, tcp_host, tcp_port}`. Name 1 to 32 of `A-Za-z0-9_-`, not `laptop`, unique. Transport `adb` or `tcp`. Label up to 60 characters | restart |
| `domains` | `[]` | List of `{name, members, grace_s 8.0, fail_threshold 3}`. Members must be known devices | restart |
| `adb` | `"adb"` | text | restart |
| `dex` | `"bin/clipbridge.dex"` | text | restart |
| `key_file` | `"copyclip.key"` | text | restart |
| `state_dir` | `"state"` | text | restart |
| `max_chars` | 800000 | integer 1 to 50,000,000 | live |
| `denylist_regex` | `[]` | list of regex patterns in Python syntax (fancy-regex), matched with search | live |
| `allow_non_text` | false | bool | live |
| `allow_images` | false | bool | live |
| `max_image_bytes` | 62914560 | integer 1 to 1,073,741,824 | live |
| `image_chunk_bytes` | 49152 | integer 1,024 to 1,048,576 | restart |
| `allow_sensitive` | false | bool | live |
| `sensitive_wipe_s` | 10.0 | number 1 to 3,600 | live |
| `direct_password_sync` | false | bool | live |
| `screenshot_backup_dir` | `""` | text, empty turns saving off | live |
| `screenshot_backup_include_devices` | true | bool | live |
| `screenshot_device_subfolders` | true | bool | live |
| `device_screenshot_paths` | `{}` | name to folder | live |
| `screenshot_exclude_from_history` | true | bool | live |
| `camera_backup` | true | bool | live |
| `camera_backup_dir` | `""` | text | live |
| `camera_device_subfolders` | false | bool | live |
| `allow_recopy` | true | bool | live |
| `adopt_on_connect` | false | bool | live |
| `filter_screenshot_previews` | true | bool | live |
| `hub_ip` | `""` | text, empty detects the Tailscale address | restart |
| `push_port` | 8387 | integer 1,024 to 65,535 | restart |
| `dedup_ttl_s` | 90.0 | number 1 to 86,400 | restart |
| `reconnect_min_s` | 1.0 | number 0.1 to 3,600, not above max | restart |
| `reconnect_max_s` | 30.0 | number 0.1 to 3,600 | restart |
| `idle_ping_s` | 60.0 | number 1 to 3,600 | restart |
| `ack_timeout_s` | 4.0 | number 0.5 to 120 | live |
| `log_level` | `"INFO"` | `DEBUG`, `INFO`, `WARNING`, `ERROR`, any case | restart |
| `autostart` | true | bool | live |
| `activity_previews` | true | bool | live |
| `tray_left_click` | `"window"` | `window` or `flyout` | live |

A config with a flat `device` and no `devices` (version 1) is migrated in memory to one device named `phone`.

Settings added in the Rust hub.

| Key | Default | Values | Applied |
| --- | --- | --- | --- |
| `hotkeys` | on, four bindings, no sending | `{"enabled", "allow_egress", "bindings": [{"id", "keys", "action", "args"}]}`, see docs/rust/HOTKEYS-AND-SHARE-PLAN.md and ADR 0009 | live |
| `devices[].availability` | `"always"` | `always` or `occasional`, see ADR 0010 | live |

## State and log files

| File | Content | Written |
| --- | --- | --- |
| `state/control.json` | `{"port", "token", "pid"}` | Start, deleted on exit |
| `state/copyclip.pid` | PID text, for the "already running" message only | Mutex taken |
| `state/running.marker` | `<pid> <YYYY-MM-DD HH:MM:SS>` | Start, deleted on clean exit |
| `state/outbox.json` | `{"<kind>:<name>": {"mime", "data_b64", "origin", "ts", "sensitive"[, "is_camera"]}}`. Images: `{"mime", "sha256", "sidecar": true, "origin", "ts", "sensitive"}` | Atomic, on change |
| `state/outbox/<key>.bin` | Image bytes, key with characters outside `A-Za-z0-9_.-` replaced by `_` | Atomic |
| `state/baseline.json` | `{"<node>": "<sha256>"}` | Atomic, on change |
| `state/paused_devices.json` | Sorted list of paused device names | Atomic |
| `logs/copyclip.log` | `YYYY-MM-DD HH:MM:SS LEVEL   logger: message`, level padded to 7. Repeats folded within 60 s (`tests/vectors/logfold.json`). Rotates at 2,000,000 bytes, 3 backups | Every record |
| `logs/crash.log` | Run headers and native crash traces | Start and crash |

Temp files are `.<name>-<random>.tmp` in the same folder. A file left behind by a crash is harmless and is ignored on load. A corrupt outbox or baseline file is logged and replaced with an empty one, never fatal.

## Threads and locks

| Thread | Job |
| --- | --- |
| Main | Tray and window message loop |
| `copyclip-winclip` | Clipboard listener window and its message loop |
| `copyclip-router`, `copyclip-preview`, `copyclip-wipe` | Hub routing, text preview holds, sensitive clip wipe |
| `copyclip-<device>` | Device supervisor: connect, pump inbound lines, reconnect with backoff |
| Reader threads, `copyclip-tcp-reader` | One per channel, lines into the transport inbox |
| `copyclip-<device>-connect` | Runs the hub's on_connect off the pump thread |
| `copyclip-tick` | Every 2 s: domain tick, read modes, outbox drain. A write queued for this PC waits while its clipboard cannot be opened |
| `copyclip-push`, `copyclip-push-client` | Push listener accept loop, one thread per connection |
| `copyclip-api`, `copyclip-api-req` | HTTP server, one thread per request |
| `copyclip-hotkeys`, `copyclip-hotkey-worker`, `copyclip-tray-refresh` | Global shortcuts, their actions, tray menu refresh |

The hub keeps its routing state behind one mutex and routes on the `copyclip-router` thread (`hub.rs`). Clipboard access runs on the `copyclip-winclip` thread (`clipboard.rs`). Read those two files for the exact lock order before changing either.

## Never run two hubs

Two hubs share the mutex name, `push_port`, `state/` and the `pkill` that each runs on connect, so a second hub would kill the first one's helpers and fight over the clipboard. The black-box tier runs a second daemon safely because it uses another mutex name, a free push port, a temporary state folder, an in-memory clipboard and TCP devices that are fakes.
