# Cutover from Python to Rust

## Preconditions

- Every row of `PARITY-TESTS.md` is green against the exe.
- `BASELINE.md` has the exe's numbers beside Python's.
- A soak run of the length the owner sets, with Python stopped and the AutoHotkey entry pointed at the exe.
- The owner's yes.

## State compatibility

The exe reads and writes `config.json`, the key file and every file in `state/` in the same format (RUNTIME.md). Unknown config keys survive a save. So Python can start again on the same files at any time during the rollback window.

## Switch

1. Merge `feat/rust-hub` into main through a PR. Tag the last commit that still runs Python `archive/python-hub`.
2. Run the installer (per user, no admin). Run `CopyClip.exe --import <repo folder>` once, which copies `config.json`, the key file and `state/` into `%LOCALAPPDATA%\CopyClip`.
3. Let the autostart plugin take the HKCU Run value `CopyClip`. Point the AutoHotkey entry at the exe and keep its healthy-instance guard (BUG-008).
4. Retire `install_autostart.ps1`, `uninstall_autostart.ps1`, `start_silent.vbs`, `start_copyclip.ps1`, `windows_app/create_shortcut.ps1` and both `.bat` launchers.
5. Run the doc sweep below, retake the README screenshots in the Tauri window against demo data, and cut v4.0.0 with the installer and the update manifest.

## Rollback during the window

Quit the exe, then start `pythonw windows_app\tray.py --config "%LOCALAPPDATA%\CopyClip\config.json"`. The flag exists since plan step A3.

## Python removal (after the rollback window)

One commit removes `core/`, `domains/`, `nodes/`, `transports/`, `windows_app/` (the UI moves to `ui/` first), `winclip.py`, `winimage.py`, `copyclip.py`, the internal Python tests and `tests/unit/test_architecture.py`. Kept: `tests/vectors/`, the black-box harness, `tools/privacy_scan.py`, `termux/`, `android/` and `android_app/`.

## Doc sweep inventory

| File | Section or phrase | Change |
| --- | --- | --- |
| README.md | "no pip dependencies", Python and Chromium requirements, run commands | Installer, WebView2, the exe |
| SETUP.md | Prerequisites, Python install, AutoHotkey section, launcher scripts | Installer and `--import` |
| CONTRIBUTING.md | Zero-dependency rules | Point at ADR 0002 and the Rust section |
| SECURITY.md | Window and `control.json` lines | Tauri window, data folder |
| ARCHITECTURE.md | Sections 1, 4, 10, 11 and 14 | Process model, crate layout, window |
| tests/README.md | Tiers | cargo tiers beside black-box |
| docs/PUBLISHING.md | Checklist | Cargo.lock, installer signing |
| NOTICE | Third-party list | Crate licences |
| .gitignore, .graphifyignore | Python entries | Rust build output |
