# Custom hotkeys and the future Quick Share: plan

Status on 2026-12-09: the hotkeys part is built and shipped in 4.0.0-alpha.2 (ADR 0009). Quick Share is parked, and the recommendation is not to build it, because Quick Share and Taildrop already send files. Written 2026-12-06 against 4.0.0-alpha.1. Decisions the owner must make are listed at the end.

## What is wanted

The owner wants global keyboard shortcuts that the owner can set, for example one to open Activity, one for Settings, one for the quick flyout, in the spirit of Win+V for the Windows clipboard history. The design must stay safe, so nothing local or remote can trigger actions it should not, and it must be ready for later additions such as a Quick Share for images, videos and GIFs from one place.

## What exists today (checked in the code)

- No hotkey of any kind exists in CopyClip. The AutoHotkey fleet owns every hotkey on this PC, including Win+Ctrl+Alt+R.
- The window and tray live in `rust/app/src/gui.rs`. `open_window(route)` already opens or focuses the main window on `overview`, `devices`, `activity`, `logs` or `settings`, and the tray flyout has its own window.
- Settings are validated and hot-reloaded through `copyclip-core::config`, served by `GET` and `PUT /api/config`, and edited in the Settings screen of `windows_app/ui/app.js`. Unknown keys round-trip, so a new `hotkeys` key does not break a rollback to Python.
- The control API is loopback only, checks Host and Origin, and needs the per-start token. Config and key files are limited to the user account.
- Image sync works up to `max_image_bytes` over the direct TCP stream or ADB chunks. There is no file, video or GIF type, no protocol version negotiation and no receive prompt.

## Measured on this PC (Windows 10.0.26300)

RegisterHotKey, tried and released at once from a scratch process.

| Combination | Result |
| --- | --- |
| Win+V, Win+Shift+V, Win+Shift+S, Win+L | refused, error 1409 (already taken by the shell) |
| Win+Ctrl+Alt+R | refused, error 1409 (held by the AutoHotkey fleet) |
| Ctrl+Alt+V, Win+Alt+V, Ctrl+Shift+C | accepted |

Consequences. Win+V cannot be replaced, so CopyClip offers its own history picker on another combination. A refusal is a normal outcome and must be shown to the owner with the reason, never hidden. Error 1409 means another program holds the key, so conflicts with the AutoHotkey scripts are caught at registration time.

## Design

### Actions and bindings, kept apart

An action is a fixed entry in a registry compiled into the exe. A binding is a trigger that points at an action id. Hotkeys are only the first trigger type. The tray menu, flyout buttons, a `CopyClip.exe --run <action>` command and an Android tile can become later triggers without new action code.

Each action carries an id, a label, a typed argument schema and a risk class.

| Risk class | Meaning | Rule |
| --- | --- | --- |
| Navigate | opens a window or route | bindable freely |
| Local | changes only local state, for example pause sync, skip the next copy | bindable freely, shows a toast |
| Egress | sends data to devices, for example send the clipboard now | off by default, bindable only after an explicit opt in, shows a toast naming the targets |
| Disruptive | restart, quit, rotate the key | never bindable to a hotkey |

First actions to ship.

- open Overview, Devices, Activity, Logs, Settings
- toggle the quick flyout, and open a history picker at the cursor that copies the chosen item back (the Win+V style replacement)
- pause or resume sync, pause for 15 minutes
- skip the next copy (a private moment that does not sync)
- send the current clipboard to all devices now (Egress)
- send the current clipboard to one named device (Egress)
- re-copy the last item received from a device

### Config shape

```json
"hotkeys": {
  "enabled": true,
  "bindings": [
    { "id": "open-activity", "keys": "Ctrl+Alt+A", "action": "open", "args": { "route": "activity" } }
  ]
}
```

Rules enforced in `copyclip-core` where they are testable with no Windows code.

- A binding needs at least one of Ctrl, Alt or Win. A bare letter or Shift plus letter is refused, because it would swallow normal typing.
- A deny list of combinations the system owns (Win+L, Ctrl+Alt+Del, Win+V and the others measured above) is refused up front with a clear message. The OS answer at registration time is still the final word.
- No duplicates, a cap of 32 bindings, strings parsed into a canonical form so `ctrl+alt+a` and `Ctrl+Alt+A` match.
- An unknown action id, a bad argument or a Disruptive action is rejected by validation and, if it ever appears in a hand edited file, skipped and logged. It never runs.
- The whole key stays hot-reloadable. Applying a change registers the new set and releases the old set as one step, and rolls back to the old set if any registration fails.

### Registration and dispatch

- Use `RegisterHotKey` semantics only. A low level keyboard hook is never used. A hook sees every key typed, looks like a keylogger to security tools and is a larger attack surface.
- First choice is the maintained `tauri-plugin-global-shortcut` crate, behind a small `HotkeyBackend` trait so a direct `RegisterHotKey` implementation in `copyclip-platform` can replace it without touching the rest. It must pass the ADR 0002 rule (maintained, compatible licence, listed in NOTICE, `cargo deny` clean).
- The OS callback only puts an action request on a channel. A worker runs it through the same `Service` calls the API uses, so a hotkey grants no power the API does not already have, and hub work never runs on the UI thread (ADR 0004).
- Per binding debounce of 300 ms and a global cap of 5 actions per second, so a stuck key or injected repeats cannot flood the hub.
- Registration happens at worker start. If it fails, the supervisor restart does not loop on it. The result is shown in `/api/status` as a `hotkeys` list with `registered`, `conflict` or `invalid` per binding, and in the Settings screen.

### Settings screen

A new Shortcuts section in Settings.

- one row per action with a key recorder, a status badge and a risk badge
- the recorder captures a combination while focused, Esc cancels, and it never traps keyboard focus
- on save the page calls `PUT /api/hotkeys` and shows per binding results, including conflicts with the reason
- Reset to defaults, a master on and off switch, and a pause for all hotkeys while Sync is paused if the owner wants that
- labels and states readable by Narrator, and the same shown beside the tray menu items

### Default keys

A proposal only. Default bindings are shipped but the master switch starts on with Navigate and Local actions only. Egress actions start unbound.

| Action | Proposed key |
| --- | --- |
| Quick flyout and history picker | Ctrl+Alt+V |
| Open Activity | Ctrl+Alt+A |
| Open Settings | Ctrl+Alt+O |
| Pause or resume sync | Ctrl+Alt+P |

Open Settings was first proposed as Ctrl+Alt+S. Windows refused it because another program held it, so the default moved to Ctrl+Alt+O.

## Security model

What this protects against, said plainly.

| Who | What they might try | Defence | Limit |
| --- | --- | --- | --- |
| A web page in the browser | call the loopback API to run actions | Host and Origin checks, token, JSON only (existing) | none new |
| Another local user | edit config to add bindings | config and key files limited to the owner account | none |
| A device on the tailnet | cause a local action | hotkeys are local triggers only and the wire protocol has no verb for them | none |
| Malware running as the same Windows user | press keys with SendInput, grab a hotkey first, edit the config | rate limits, no Disruptive actions, Egress opt in with a toast, conflicts shown | Same account malware can do these things to any app, so this is damage limiting and not prevention |
| A bad config or a bug | run an unknown or dangerous action | fixed action registry, validation, fail closed, no `run program` action ever | none |

Rules that follow.

- There is no action that runs a program, a script or a shell command, now or later. Customisation means choosing keys for built in actions, not defining new commands.
- Hotkey presses and their results are logged as the action id only. The key combination is not secret, and no other keystroke is ever seen.
- Egress actions respect the existing sensitive clipboard policy and the denylist, so a hotkey cannot send what a normal sync would block.
- Windows does not deliver hotkeys on the lock screen or secure desktop, and that is kept.

The promise is limited on purpose. No design stops code that already runs as the owner, and the plan does not claim it does.

## Future proofing for Quick Share

Hotkeys are the first user of three foundations that Quick Share also needs.

1. The action registry and risk classes, so `share.send_files` is one more entry with class Egress and its own confirmation.
2. A config section with strict defaults, off until enabled, validated in core.
3. Protocol version negotiation. Today there is none, and the BUG-026 upgrade showed that old and new sides simply fail. A `CAPS` exchange in the handshake, ignored by old peers, lets new transfer verbs be added without breaking a device that has not updated.

Quick Share design notes, for a later plan of its own.

- One Transfer object for file, image, video and GIF with id, sanitised name, MIME, size, SHA-256 and a time to live. Old image sync becomes one kind of transfer.
- Large data moves as binary frames over the direct stream with resume, not as base64 lines. ADB chunks stay as a small fallback.
- Receiver controls per device. Ask, auto accept small images, or block. Files are saved in a dedicated folder, never opened automatically, and marked with the Zone.Identifier stream so SmartScreen applies.
- Hard rules on names and types. Strip paths, reject reserved and alternate stream names, block executable and script extensions, check the real type against the declared one, cap sizes, cap GIF frames and pixels so a decompression bomb cannot exhaust memory.
- Per transfer authentication with a key derived from the shared key (HKDF), a nonce and a time window against replay, and the SHA-256 checked before the file is released to the owner.
- Open question for the owner. Tailscale encrypts the link today. An application level AEAD (ChaCha20-Poly1305) on top would protect files if the tailnet access rules are ever wide.
- Optional EXIF and location stripping for images before they leave the PC.
- Surfaces. Drag onto the flyout, a hotkey for the clipboard files, the Android share sheet and a tile, and an Activity row for each transfer.

## Phases

| Phase | Work | Exit check |
| --- | --- | --- |
| H0 spike | Register through the plugin from the Tauri shell beside the hub threads. Measure latency, repeat handling, behaviour across lock and unlock, monitor changes, and refusal reporting. Write `docs/bugs/SPIKE-RUST-HOTKEYS.md` | A real press runs an action in under 100 ms and a refused key reports 1409 with a name |
| H1 core | `copyclip-core::hotkeys` with the parser, deny list, validation and the action registry. Vectors in `tests/vectors/hotkeys.json`. Config key added with hot reload | Unit and vector tests pass, a hand edited bad file is skipped and logged |
| H2 platform | `HotkeyBackend` trait, plugin implementation, dispatcher, debounce, rate limit, status list | Black-box test starts an isolated instance with a unique combination and fires it with SendInput |
| H3 API and UI | `GET` and `PUT /api/hotkeys`, a check route, the Shortcuts section, tray accelerators, Narrator pass | API fuzz and error cases pass, the screen works with the keyboard alone |
| H4 hardening and docs | Security tests (flood, unknown action, bad config, file permissions), ADR 0009, updates to CONTROL-API, RUNTIME, SECURITY and the README | Full test tiers green, privacy scan clean, owner live check on this PC |
| S0 share design | Separate plan for Quick Share after H4, starting with the `CAPS` handshake and a size and type threat model | Owner approves that plan |

Rollback. Hotkeys are a config key the Python hub ignores. Turning `hotkeys.enabled` off, or removing the key, restores today's behaviour with no restart of the devices.

## Decisions needed from the owner

1. Is a built in history picker on Ctrl+Alt+V what is wanted in place of Win+V, which Windows will not release.
2. Default key set and prefix. Ctrl+Alt+letter is proposed, and Win+Alt+letter also registered here.
3. Whether Egress actions should exist at all in the first release, or wait for Quick Share.
4. OK to add one maintained dependency (`tauri-plugin-global-shortcut`), or prefer a direct `RegisterHotKey` module with no new crate.
5. Quick Share timing and whether application level encryption is wanted on top of Tailscale.

## Built so far (2026-12-06, branch feat/hotkeys)

Phases H0 to H4 are done except the owner's own use. What changed from the plan while building it is listed so the plan and the code agree.

| Plan said | Built |
| --- | --- |
| Use the Tauri global shortcut plugin first | A direct `RegisterHotKey` thread in `copyclip-platform::hotkey`, with no new dependency. Reason in ADR 0009 |
| At least one of Ctrl, Alt or Win | Win alone, or two modifiers, or a function key with one modifier. Ctrl+C style keys would break typing everywhere |
| Roll back if any registration fails | A refused key is reported as In use elsewhere and the rest still register. A conflict with the owner's AutoHotkey scripts is normal, not an error |
| Actions listed in the plan | Shipped actions are open (five screens), flyout, pause-toggle, pause for N minutes and send-clipboard. Skip the next copy, send to one device and re-copy the last item need hub support and are not built |
| Default keys as a proposal | Ctrl+Alt+V flyout, Ctrl+Alt+A Activity, Ctrl+Alt+O Settings, Ctrl+Alt+P pause. Any program can already hold a combination, so a conflict shows in Settings |

Evidence. Unit tests in core (parser, deny list, validation, limiter, registry) and platform (two hosts, conflict, release). A live system test, `tests/test_rust_hotkeys_live.py`, passed all 8 checks on 2026-12-06 with real key presses, including a key press that ran its action in about 82 ms on a debug build, debounce of rapid repeats, refusal of reserved or unsafe settings with the file left untouched, a key held by another program reported as a conflict, hotkeys switched off releasing the keys, and sending needing the opt in.

Quick Share (S0) is not started. Its foundations are in place, the fixed action registry with risk classes and the validated config section. Protocol version negotiation is the next piece and needs its own plan.
