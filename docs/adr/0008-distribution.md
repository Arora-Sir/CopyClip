# ADR 0008: Per-user installer, signed updater and a data folder

- Status: accepted
- Date: 2026-11-25

## Context

Today CopyClip runs from a git checkout with Python installed, and its config, key, state and logs live inside that checkout. That is fine for the maintainer and a barrier for anyone else.

## Decision

- A Tauri NSIS installer in `currentUser` mode, so no admin rights are needed. It installs the exe, the dex and the UI, adds a Start menu entry and an uninstaller, and uses the WebView2 download bootstrapper when the runtime is missing.
- Updates come from GitHub Releases through the Tauri updater plugin. Update packages are signed with a key that is kept outside the repository and never committed.
- Config, key, state and logs live in `%LOCALAPPDATA%\CopyClip`. `CopyClip.exe --import <folder>` copies them once from a Python checkout.
- `adb` still comes from config or PATH, with a clear first-run message when it is missing.
- Code signing of the installer for SmartScreen is the owner's call, because it costs money.

## Consequences

The repo folder stops being the runtime folder after cutover, so the git checkout can be cleaned or moved without touching a running install. The updater key needs a backup plan before the first release that uses it.
