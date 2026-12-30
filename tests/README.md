# CopyClip tests

## Tiers

| Tier | Where | Touches | How to run |
| --- | --- | --- | --- |
| rust | `rust/` | Nothing outside the process, apart from temp files and two ignored real-clipboard tests | `cargo test --workspace` in `rust/` |
| tools | `tests/unit/` | Nothing outside the process | `python tools/run_tests.py` |
| black-box | `tests/blackbox/` | A second daemon with its own mutex, free ports, temp state, an in-memory clipboard and two fake TCP devices | `python tools/run_tests.py --blackbox "<full path to copyclip.exe>"` |
| backup | `test_rust_backup.py` | An isolated headless instance with temp files | `COPYCLIP_RUST_EXE=<full path> python tests/test_rust_backup.py` |
| session end | `test_rust_session_end.py` | An isolated instance with temp files and a tray icon for a few seconds | `COPYCLIP_RUST_EXE=<full path under rust/target> python tests/test_rust_session_end.py` |
| hotkeys | `test_rust_hotkeys_live.py` | An isolated instance, and real key presses on the desktop once it is idle for 15 seconds | `COPYCLIP_SYSTEM_TESTS=1 COPYCLIP_RUST_EXE=<full path> python tests/test_rust_hotkeys_live.py` |
| device | `test_e2e.py`, `test_three_device.py`, `test_live_features.py`, `test_large_image_transfer.py`, `test_scroll_capture_live.py`, `benchmark_mesh_speed.py` | Real phones and tablets, and the real clipboard | `COPYCLIP_DEVICE_TESTS=1 python tools/run_tests.py --device tests/test_e2e.py` |

The black-box tier is safe beside a running CopyClip. The full path matters, because the harness starts the daemon from the repository root.

Quit CopyClip before a device script that starts its own daemon. The scripts read the installed app's `config.json` and log from `%LOCALAPPDATA%\CopyClip` (see `device_env.py` for the overrides). The device scripts were last run against the Python hub and have not been run against the Rust build yet.

`tests/vectors/` holds tables recorded from the Python hub before it was removed. The Rust tests replay them, so treat them as frozen unless behaviour changes on purpose.

`winclip.py` and `winimage.py` in this folder are the clipboard helpers the device scripts use to read and write the PC side.

## Rules for new tests

- A Rust or tools test must never touch the clipboard, a device or a fixed port.
- No sleeps to wait for behaviour. Poll with a deadline, or use a fake clock.
- A test that records current behaviour says so in a comment, so a deliberate change is visible in review.

Device test notes, checked 2026-12-09: `test_e2e.py` and `test_three_device.py` start their own daemon, so run them with `COPYCLIP_DAEMON_CMD` set to the installed exe plus `--headless --replace`, which takes over from the running app and lets its watchdog bring it back afterwards. `test_three_device.py` needs the phone, the tablet and the Pixel all online. `test_large_image_transfer.py` needs `camera_backup` on, so switch it on through `PUT /api/config` for the run and back off afterwards. `test_scroll_capture_live.py` simulates the capture. A real one needs a person.

Before a release that changes the encryption or hashing libraries, run `test_rust_backup_compat.py` with `COPYCLIP_RUST_EXE` set to the new build and `COPYCLIP_OLD_RUST_EXE` set to the previous release exe. It exports a password backup on one build and restores or previews it on the other, in both directions.
