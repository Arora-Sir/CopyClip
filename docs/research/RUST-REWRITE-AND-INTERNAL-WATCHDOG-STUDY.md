# Rust rewrite and internal watchdog study

## Status

- First written 2026-11-15, reviewed 2026-11-18 and 2026-11-19, rewritten 2026-11-25 after the plan was approved.
- The rewrite is under way on branch `feat/rust-hub`. The contract a port must meet is in [docs/rust/](../rust/README.md), the decisions are in [docs/adr/](../adr/), and the stages are summarised at the end of this file.
- Maintainer decisions of 2026-11-19 still hold: a full rewrite on a parallel branch, Python in production until Rust passes parity, then one switch. Dependencies are allowed for the Rust code under [ADR 0002](../adr/0002-dependency-rule.md). A standalone app window replaces the Chromium app window, decided on 2026-11-25 as a Tauri 2 window that hosts the existing HTML UI ([ADR 0005](../adr/0005-tauri-shell-for-the-html-ui.md)).

## What Rust is expected to improve

None of these is measured yet. The Python numbers and the missing measurements are in [BASELINE.md](../rust/BASELINE.md). Rust figures are projections until the same tool measures the exe.

- One installed exe instead of a Python runtime and a git checkout. It still ships with `clipbridge.dex` and still needs `adb.exe`.
- Lower and more predictable memory. CPython already frees most memory at once by reference counting, so the gain is mostly the interpreter's own baseline, not garbage collection pauses.
- Faster cold start. The supervisor saves only seconds on recovery, because the AutoHotkey watchdog already restarts a missing tray.
- No interpreter lock. SHA-256 and base64 gains are probably small, because `hashlib` already releases the lock on large buffers.
- A supervisor process in the same exe, so a crash is recovered without the AutoHotkey fleet.

## What Rust does not change

- The device helper stays Java. Android lets very few identities read the clipboard in the background. The shell UID through `app_process` is the one this project uses. Focused apps, input methods and privileged tools such as Shizuku are the others, and none of them needs to be in this project. See [ADR 0003](../adr/0003-java-helper-and-frozen-wire.md).
- The Win32 clipboard quirks. ERROR_CLIPBOARD_NOT_OPEN (1418) after a successful open, NULL handles right after a write, and the need for both DIB formats are operating system behaviour. Which process holds the clipboard during the 1418 errors is still unknown. Every workaround is listed in [QUIRKS.md](../rust/QUIRKS.md).
- Device and network behaviour: locked devices, Samsung echo, Wi-Fi latency. The real bugs so far were in these layers.
- `adb.exe`. Talking to port 5037 directly still needs the adb server running, and replacing adb entirely would mean implementing RSA authentication and wireless pairing. Spawning `adb.exe` stays.
- BUG-016's orphaned helpers were processes left running on the device, not zombies on the PC, so the `pkill` on connect stays whatever the hub is written in.

## Supervisor design

Operating systems end a process completely when it crashes, so recovery needs a second process.

1. `CopyClip.exe` with no flags is the supervisor. It holds its own mutex, starts `CopyClip.exe --worker` inside a job object that kills the worker if the supervisor dies, and waits on the worker handle at zero CPU.
2. Exit code 0 (Quit) ends the supervisor too.
3. Any other exit is logged to `logs/supervisor.log`, kept separate from the worker's `crash.log`. The supervisor waits 500 ms and starts a fresh worker.
4. More than 5 crashes in 60 seconds stops the restarts and logs a final error, so a crash loop cannot burn the CPU.
5. The worker runs the hub threads and the tray and window event loop. The web content renders in WebView2's own processes, so a renderer crash loses the window and not sync ([ADR 0004](../adr/0004-ui-failure-never-stops-sync.md)).

Alternatives:

- `RegisterApplicationRestart` restarts only an app that ran for at least 60 seconds, and not after a clean exit or a hang kill. Not used.
- A Windows service runs in session 0 and cannot reach the user's clipboard or tray, so it is dropped.

## AutoHotkey after the switch

The maintainer's AutoHotkey fleet (outside this repo) restarts the tray today through a helper that renames `pythonw.exe` and parses command lines over WMI. With the exe it becomes a plain process check on `CopyClip.exe`. The reload hotkey must keep the healthy-instance guard, because restarting a healthy daemon dropped the next device clip before BUG-008 was fixed, and a restart still costs a reconnect. The supervisor gives sub-second recovery inside the session, and the AutoHotkey check stays as insurance when the whole process tree is gone.

## Stages

- A, on main: the BUG-026 handshake fix (done), privacy scan guards for Rust files (done), shared vectors (done), the black-box tier (done), this documentation pack, and the baseline measured on an idle PC.
- B, spikes on the branch: clipboard with every retry, the Tauri shell against the UI, deterministic PNG, single instance. Then go or no-go.
- C, the build on `feat/rust-hub`: core, platform, transports and nodes, control API, tray and windows, supervisor, installer and updater.
- D, parity and soak: every row of [PARITY-TESTS.md](../rust/PARITY-TESTS.md) green, the baseline for the exe, a soak run.
- E, cutover and Python removal: [CUTOVER.md](../rust/CUTOVER.md).

The Python unit, system and black-box tiers stay as the safety net until stage E. The old phase 1 plan to check byte equivalence with `tests/test_imaging.py` is replaced by the vectors and the platform tests, because that script writes the real clipboard and cannot run while the daemon runs.
