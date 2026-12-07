# ADR 0009: Global hotkeys choose keys for a fixed set of actions

- Status: accepted
- Date: 2026-12-06

## Context

The owner wants global keyboard shortcuts for CopyClip, set by the owner. Anything that listens for keys or maps keys to actions widens what a local program, a bad config file or a bug can make CopyClip do. The tool also has to take later additions, such as Quick Share, without a redesign.

## Decision

- A binding picks a key for a built in action. The actions are a fixed registry in `copyclip-core::hotkeys` (`ACTIONS`). There is no action that runs a program, a script or a command, now or later.
- Each action has a risk class. Navigate and Local actions can be bound freely. Egress actions (they send data to devices) need `hotkeys.allow_egress` and are checked again when the key is pressed. Disruptive actions (quit, restart, rotate the key) are not in the registry, so a hotkey can never reach them.
- Keys are registered with `RegisterHotKey` on one thread in `copyclip-platform::hotkey`. A keyboard hook is never installed, because a hook sees every key typed.
- The platform code is a direct Win32 call and not the Tauri global shortcut plugin. It adds no crate, the unsafe code is about 120 lines behind a small interface, and it is tested without Tauri.
- The press callback only passes an id to a worker thread. The worker applies a per binding debounce and a cap of 5 actions per second, then calls the same `Service` methods as the API. A hotkey grants nothing the API does not.
- Settings validation is strict when the owner saves and forgiving when the file is read. A bad or unknown binding is skipped and reported, and the rest still work. A setting that is not an object turns hotkeys off.
- `hotkeys` is a Rust only config key outside the Python parity lists, so the Python hub ignores it and rollback keeps working.
- A refused registration (Windows error 1409) is a normal result. It is shown per key as In use elsewhere and never stops sync or the other keys.

## Adding an action later

1. Add a row to `ACTIONS` with an id, a label and a risk class, and the argument rule in `check_args`.
2. Add the arm in `run_action` in `rust/app/src/hotkeys.rs`, calling an existing `Service` method.
3. Add the entry to the add list in `shortcutsGroup` in `windows_app/ui/app.js`.
4. Add a case to the tests in `hotkeys.rs` and, for a visible effect, to `tests/test_rust_hotkeys_live.py`.

An Egress action gets its own confirmation text. A Disruptive action is refused by design and needs a new ADR.

## Consequences

Customisation is choosing keys, not writing commands, which keeps the attack surface small. Quick Share becomes one more registry entry with its own risk class. A program running as the owner can still press keys or edit the config, which no design prevents, and the plan says so.
