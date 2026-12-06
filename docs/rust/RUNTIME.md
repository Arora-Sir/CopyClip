# Runtime: processes, start-up, files and threads

How the daemon runs today (Python) and the shape it takes after the port (Rust plus a Tauri 2 window). Decisions are in `docs/adr/`.

## Processes

Today:

```text
pythonw.exe windows_app\tray.py      hub, device nodes, push listener, control API, tray icon
  adb.exe -s <serial> shell -T ...   one per connected Android device, the ClipBridge line channel
brave.exe or msedge.exe --app=...    the window, a separate browser process with a private profile
```

After the port:

```text
CopyClip.exe                  supervisor, no window runtime, holds Local\CopyClipSupervisor, owns a kill-on-close job object
  CopyClip.exe --worker       hub, nodes, push listener and control API on std threads, tray and windows on the main thread
    adb.exe ...               as today
    msedgewebview2.exe        only while a window is open
```

The worker holds `Local\CopyClipDaemonSingleton`, the same mutex as Python, so the two can never run together.

## Entry points and flags

| Command | Purpose |
| --- | --- |
| `pythonw windows_app\tray.py` | Normal run with tray icon |
| `tray.py --replace` | Stop the running instance (only if its image is python, pythonw, copyclip or copyclip_python) and take over |
| `tray.py --open-ui` | Open the window after start |
| `tray.py --legacy-ui` | Old Tk dashboard (not ported) |
| `tray.py --config <file> --logs-dir <dir>` | Run on another config and log folder |
| `tray.py --headless --no-clipboard --instance <name>` | No tray, window or autostart change, an in-memory clipboard and a separate mutex. Used by `tools/run_tests.py --blackbox` |
| `python copyclip.py` | Console daemon without the tray and control API |
| `python copyclip.py --status` | Report from the running daemon's API, or a one-shot connectivity check when none runs |

The Rust exe accepts the same flags, plus `--worker` (internal), `--import <folder>` (copy config, key and state from a Python install) and `--status`.

## Start-up order (tray.py main)

1. Parse flags. Load and validate config. Problems show a message box (stderr in headless) and exit with code 2.
2. Set up logging into the logs folder.
3. Take the single-instance mutex. Already running: exit 0 quietly, or take over with `--replace`.
4. Crash diagnostics: write `state/running.marker`, warn when the previous run left it behind (unless this start replaced it), open `logs/crash.log`.
5. Register or remove the HKCU Run value `CopyClip` from `autostart` (skipped in headless).
6. Build the hub: the laptop node, one Android node per enabled device, domains, policy, outbox, dedup, baseline store.
7. Start the hub (every node starts its own supervisor thread), then the push listener.
8. Start the control API and write `state/control.json`.
9. Run the tray message loop, or wait for `/api/quit` in headless.
10. On exit: stop the API, delete `control.json`, stop the push listener and the hub, release the mutex, remove `running.marker`.

## Restart, quit and autostart

- Restart (`/api/restart`) starts a new daemon with the same flags plus `--replace` (and `--open-ui` outside headless). The new one terminates the old one and opens the window. Measured at about 2 s from click to window on 2026-11-19.
- Quit (`/api/quit`, tray Quit) destroys the tray window, which ends the message loop and runs the exit steps.
- Autostart is the HKCU Run value `CopyClip` pointing at pythonw and `tray.py`. The Rust build uses the Tauri autostart plugin, which writes the same key.
- The maintainer's AutoHotkey fleet also restarts the tray when it is missing. Its guard must keep checking for a healthy instance before starting one, because a restart while sync was healthy caused BUG-008. The AHK scripts live outside this repository.

## Configuration

`config.json` beside the code today, `%LOCALAPPDATA%\CopyClip\config.json` after the port. Unknown keys and keys starting with `_` are preserved on save. Saves are atomic (temp file in the same folder, fsync, replace). Validation messages are pinned in `tests/vectors/config.json`. Relative paths (`dex`, `key_file`, `state_dir`) resolve against the install folder.

| Key | Default | Range or values | Live reload |
| --- | --- | --- | --- |
| `devices` | `[]` | List of `{name, device, transport, enabled, label, tcp_host, tcp_port}`. Name 1 to 32 of `A-Za-z0-9_-`, not `laptop`, unique. Transport `adb` or `tcp`. Label up to 60 characters | restart |
| `domains` | `[]` | List of `{name, members, grace_s 8.0, fail_threshold 3}`. Members must be known devices | restart |
| `adb` | `"adb"` | text | restart |
| `dex` | `"bin/clipbridge.dex"` | text | restart |
| `key_file` | `"copyclip.key"` | text | restart |
| `state_dir` | `"state"` | text | restart |
| `max_chars` | 800000 | integer 1 to 50,000,000 | live |
| `denylist_regex` | `[]` | list of Python regex patterns, matched with search | live |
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

Settings only the Rust hub knows. The Python hub ignores them, so a rollback keeps working, and they stay out of the Python parity lists.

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
| Main | Tray message loop |
| `copyclip-winclip` | Clipboard listener window and its message loop |
| `copyclip-<device>` | Device supervisor: connect, pump inbound lines, reconnect with backoff |
| `copyclip-adb-reader`, `copyclip-tcp-reader` | One per channel, lines into the transport inbox |
| `copyclip-<device>-connect` | Runs the hub's on_connect off the pump thread |
| `copyclip-tick` | Every 2 s: domain tick, read modes, outbox drain |
| `copyclip-push`, `copyclip-push-client` | Push listener accept loop, one thread per connection |
| `copyclip-api` | HTTP server, one thread per request |
| Timers | Preview hold (2.5 s), sensitive wipe, pause expiry, restart and quit delays |

`Hub._route_lock` serialises routing. `node.write()` runs under it, so a slow device write (up to the ACK wait) holds back other routing. The outbox drain takes the lock per entry, not for the whole drain. `winclip._ACCESS_LOCK` serialises every clipboard open inside the process.

## Never run two hubs

Two hubs share the mutex name, `push_port`, `state/` and the `pkill` that each runs on connect, so a second hub would kill the first one's helpers and fight over the clipboard. The black-box tier runs a second daemon safely because it uses another mutex name, a free push port, a temporary state folder, an in-memory clipboard and TCP devices that are fakes.
