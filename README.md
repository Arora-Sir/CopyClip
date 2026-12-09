# CopyClip

![CopyClip: one clipboard across your Windows PC and your Android phones and tablets](docs/images/banner.png)

**One clipboard across your Windows PC, your phone, your tablet and any other Android device. No cloud, no account, no app on the phone, one installer on the PC.**

Copy on any device, paste on any other. Text, images and screenshots, with a modern Windows window for status, history and settings.

```
copy on the PC     ->  every device has it
copy on a phone    ->  the PC and every other device have it
copy a screenshot  ->  pasteable everywhere, and saved to a folder on the PC
```

> Status: used daily since August 2026 on one Windows 11 PC with a Samsung phone, a Samsung tablet and an old Pixel. It talks to devices through `adb`, so it needs Android and does not work with iPhone or iPad. The documented history of what broke and how it was fixed is in [docs/bugs](docs/bugs/README.md).

## The Windows app

![CopyClip overview: status band, devices and recent activity side by side](docs/images/overview.png)

A small tray service keeps clipboards in sync. Click the tray icon to open the CopyClip window (Windows 11 style, follows your light or dark setting, keyboard accessible, readable at any display scale).

| Screen | What it does |
| :--- | :--- |
| **Overview** | One-glance health ("All devices connected"), delivered / waiting / skipped counts, every device with a sync switch, recent clips, quick actions, and a clear banner with a Retry button when a device is unreachable |
| **Devices** | List and detail for each device, health checks (ADB reachable, authorised), add, edit and remove with a built-in connection test, sync groups for devices that already mirror each other |
| **Activity** | Every clip that moved: where it came from, where it went, how long it took, and the reason when it was skipped. Text previews stay in memory on the PC; sensitive clips never get a preview. Every text or picture row has a copy button at its right end, and pictures show as thumbnails with a **Copy full image** button in the detail panel |
| **Logs** | Live log with level, device and text filters, repeated errors folded into one line with a count, copy, export and archive |
| **Settings** | Everything configurable, with inline validation, an unsaved-changes bar, and a "Needs restart" tag on the few settings that cannot apply live |
| **Keyboard shortcuts** | Global keys for the flyout, each screen and pausing sync, changeable in Settings. A key another program already holds is shown as in use. Actions that send data stay off until you allow them |
| **Backup and restore** | One file with settings, devices and shortcuts. With a password it is encrypted and carries the shared key, so a new PC can talk to your devices. You see what is in a file before restoring it |
| **Tray menu / flyout** | Pause for 15 minutes, 1 hour or until resumed, per-device pause (remembered across restarts), send the current clipboard, recent pictures you can copy again, open the screenshots folder, quit. Optionally a compact flyout instead of the window |

| Activity | Tray flyout |
| :--- | :--- |
| ![Activity: every clip with where it came from, where it went and a copy button](docs/images/activity.png) | ![Tray flyout: devices and quick actions](docs/images/flyout.png) |

| Devices | Logs | Settings |
| :--- | :--- | :--- |
| ![Devices](docs/images/devices.png) | ![Logs](docs/images/logs.png) | ![Settings](docs/images/settings.png) |

The screenshots show made-up devices and text from an isolated test setup.

The window is drawn by the WebView2 runtime that ships with Windows 11. Closing it frees that memory, and a failure in the window never stops clipboard sync.

## What is different about it

- **Nothing to install on the phone.** The on-device helper (`ClipBridge`) runs as Android's shell user over a plain `adb` connection, the same mechanism `scrcpy` uses. No root, ever. An optional small Android app exists only for manual "Send Clip" from a device that cannot be reached.
- **Built around how Samsung actually behaves.** Samsung Continuity already mirrors a phone and a tablet, so CopyClip writes to one of them and lets Samsung distribute, then checks that the echo arrived and falls back to writing both if it did not. The clip's identity is its content hash, because Samsung rewrites clip labels.
- **A locked phone cannot receive clips.** Android denies clipboard access under the lock screen. CopyClip queues the clip in a durable outbox and delivers it the moment you unlock, instead of losing it.
- **Careful with sensitive clips.** One-time codes and password-manager copies are dropped by default. If you opt in, they stay out of Windows clipboard history and cloud sync, are never written to disk, and clear themselves after a timer.
- **Small and self-contained.** One per-user installer, a Rust program with a short, audited list of libraries (`docs/adr/0002-dependency-rule.md`), and one readable Java file on the device.
- **Measured, not assumed.** Every behaviour above comes from a device experiment written up in [docs/bugs](docs/bugs/README.md) before the code was built on it.

### Measured performance

120 benchmark runs across 12 device pairs over a Tailscale mesh. Details: [docs/sessions/SESSION-2026-09-04.md](docs/sessions/SESSION-2026-09-04.md).

| Content and path | Average (median) | Best |
| :--- | ---: | ---: |
| Android to PC write (text) | 0.2 ms (0.1 ms) | 0.1 ms |
| PC to phone (text) | 391 ms (364 ms) | 317 ms |
| PC to tablet (text, via Samsung) | 348 ms (319 ms) | 283 ms |
| Phone screenshot to PC | 842 ms (835 ms) | 728 ms |
| Tablet screenshot to PC | 1,128 ms (1,082 ms) | 985 ms |
| Idle Android CPU | 0.0% | 0.0% |

Largest verified text clip: 93,247 characters, byte exact, including emoji, Devanagari, tabs and CRLF. The default cap is 800,000 characters.

## Requirements

- Windows 11.
- [Tailscale](https://tailscale.com) on the PC and the devices, so they can reach each other.
- Android devices with Wireless debugging turned on, and `adb` (Android platform-tools) on the PC.

## Quick start

1. Download the installer from the [releases page](https://github.com/Arora-Sir/CopyClip/releases) and run it. It installs for your user only.
2. Open CopyClip from the tray, go to **Devices** and add each device with its Tailscale address and port 5555.
3. Turn on **Start CopyClip when I sign in** in Settings.

The Rust app is in alpha. The latest build is [4.0.0-alpha.3](https://github.com/Arora-Sir/CopyClip/releases/tag/v4.0.0-alpha.3), a pre-release, and Settings can check for newer ones. The last stable release of the older Python app is [3.0.0](https://github.com/Arora-Sir/CopyClip/releases/tag/v3.0.0). Full runbook, including phone setup and the optional tiers: [SETUP.md](SETUP.md).

## Configuration

Most settings change live from the window. Everything is validated before it is saved, and `config.json` is written atomically, so a bad value can never leave a half-written file. A problem is reported in plain words, all at once.

| Key | Meaning | Applies |
| :--- | :--- | :--- |
| `devices[]` | `name`, optional `label`, `transport` (`adb` or `tcp`), `device` (address and port), `enabled` | restart |
| `domains[]` | Devices that mirror each other by themselves (Samsung Continuity) | restart |
| `hub_ip` | This PC's Tailscale address as the devices see it. Empty detects it automatically | restart |
| `push_port` | Port devices dial in to for "Send Clip" (1024 to 65535) | restart |
| `allow_images`, `max_image_bytes` | Whether images sync, and the largest one. Oversized images are skipped and logged, never cut short | live |
| `max_chars`, `denylist_regex`, `allow_non_text` | Text size cap (skipped whole, never truncated), patterns that must never sync | live |
| `allow_recopy` | Copying the same text again resends it everywhere | live |
| `filter_screenshot_previews` | Samsung adds a small preview image next to each screenshot. `true` holds images under 60 KB for 2.5 seconds and drops the preview if the full picture follows, so it never shows up as a clip of its own | live |
| `adopt_on_connect` | `false` keeps a reconnect from overwriting what you just copied with a device's older clip | live |
| `allow_sensitive`, `sensitive_wipe_s`, `direct_password_sync` | Sensitive clips: opt-in, the auto-clear timer, and the explicit "keep in history" mode | live |
| `screenshot_backup_dir`, `screenshot_backup_include_devices`, `screenshot_device_subfolders`, `device_screenshot_paths`, `screenshot_exclude_from_history` | Where screenshots are saved, per-device folders, and keeping synced images out of Win+V history | live |
| `camera_backup`, `camera_backup_dir`, `camera_device_subfolders` | Back up camera photos from your devices | live |
| `ack_timeout_s` | How long a write waits for the device's confirmation | live |
| `autostart`, `activity_previews`, `tray_left_click` | Start at sign-in, clip previews in Activity, what a tray click opens | live |
| `log_level` | `DEBUG`, `INFO`, `WARNING` or `ERROR` | restart |

Devices are addressed by raw Tailscale IP, never by name, which avoids DNS resolution problems on a tailnet.

## Privacy and security

- **Your clips stay on your devices and your tailnet.** There is no server and no account. The one request to the internet is the update check, made only when you press the button, which reads the public release list from GitHub.
- **The window talks to the app over loopback only.** The control API binds to `127.0.0.1`, needs a random per-run token, rejects foreign `Host` and `Origin` headers, and serves a fixed list of files. The black-box tests in [tests/blackbox](tests/blackbox) check these rules.
- **The shared key never leaves your machines**, unless you put it in a password protected backup. Authentication between the PC and a device is a mutual HMAC-SHA256 challenge before any clipboard data is processed.
- **Nothing personal is published.** `config.json`, logs, runtime state and local AI-assistant config are git-ignored. `python tools/privacy_scan.py` checks the repository for private IPs, personal paths, email addresses and secrets, and a test fails if it finds any. Details: [SECURITY.md](SECURITY.md).

Sensitive clips in more detail: Android apps tag one-time codes and passwords with `EXTRA_IS_SENSITIVE`. By default those clips are dropped at the device. With `allow_sensitive` on, they sync with `CF_CAN_INCLUDE_IN_HISTORY = 0` and `CF_CAN_UPLOAD_TO_CLOUD = 0` on Windows, stay in memory only (never in `outbox.json`), and clear after `sensitive_wipe_s` seconds. Copying anything else first cancels the pending clear.

## Testing and reliability

```bash
cargo test --workspace                                      # in rust/, the logic and Windows code
python tools/run_tests.py                                   # the repository tools
python tools/run_tests.py --blackbox "<full path to copyclip.exe>"   # a built daemon driven from outside, no devices, no clipboard
COPYCLIP_DEVICE_TESTS=1 python tools/run_tests.py --device tests/test_e2e.py   # real devices
```

- The black-box tier runs a second daemon with its own ports and fake devices, so it is safe beside a running CopyClip. The device tier needs an explicit opt-in. See [tests/README.md](tests/README.md).
- Documented bugs and device spikes, each with the evidence that found it, are in [docs/bugs](docs/bugs/README.md). A bug stays open until it is confirmed fixed in real use, not just when a test passes.
- Session logs from the work are in [docs/sessions](docs/sessions).

## Troubleshooting

**A device shows Offline.** The Overview banner shows the last error and a Retry button. After a phone reboot, wireless debugging may need re-arming once with the device on USB: `adb -d tcpip 5555`. Each device reconnects on its own, so one offline device never stops the others.

**Nothing arrives and the log shows a lock.** Android blocks clipboard access while locked. The clip waits in the outbox and applies on unlock. This is not a bug.

**A synced screenshot is missing from Win+V but pastes fine.** That is the default of `screenshot_exclude_from_history`: a large image was found to evict your other history entries. Turn it off in Settings to list synced images, and accept the eviction risk. See [BUG-005](docs/bugs/BUG-005-duplicate-screenshot-push.md).

**Health check from a terminal:** `CopyClip.exe --status`. If CopyClip is running it asks the running service instead of starting a second one.

**The window does not open.** Check the Logs screen or `%LOCALAPPDATA%\CopyClip\logs\copyclip.log` for `copyclip.tray` lines. The window needs the WebView2 runtime, which the installer adds if it is missing.

## Project layout

```
CopyClip/
  rust/app/                tray, windows, control API, device transports, supervisor
  rust/crates/             copyclip-core (routing, policy, config, backup) and copyclip-platform (Windows code)
  ui/                      index.html, app.css, app.js: the window
  android/                 ClipBridge source (Java) and build script
  android_app/             optional Android app for the manual Send Clip fallback
  termux/                  alternative device node
  tools/                   run_tests.py, privacy_scan.py, measure_baseline.py, device audit
  tests/                   black-box and device tests, shared vectors
  docs/                    adr/, bugs/, rust/, sessions/, images/
```

The Python app that preceded this one is kept at git tag `archive/python-hub-final`.

Further reading: [ARCHITECTURE.md](ARCHITECTURE.md) (why the code is shaped this way), [SETUP.md](SETUP.md), [CONTRIBUTING.md](CONTRIBUTING.md), [docs/PUBLISHING.md](docs/PUBLISHING.md).

## Acknowledgements

CopyClip stands on the work of others, and several of its decisions were made by reading their source:

- **[scrcpy](https://github.com/Genymobile/scrcpy)** by Genymobile: the technique of reaching Android's clipboard as the shell user through `app_process`, which is the foundation of ClipBridge.
- **[Shizuku](https://github.com/RikkaApps/Shizuku)** and **Shizuku-API** by RikkaApps: the model for privileged helpers without root, and the reference for the optional Android app.
- **[ClipCascade](https://github.com/Sathvik-Rao/ClipCascade)**, **[KDE Connect](https://github.com/KDE/kdeconnect-android)**, **[clipper](https://github.com/majido/clipper)**, **[AdbClipboard](https://github.com/PRosenb/AdbClipboard)** and **[ClipboardHelper](https://github.com/Potato-DiGua/ClipboardHelper)**: prior art whose designs and limits shaped what CopyClip does differently. What each contributed is recorded in [docs/PRIOR_ART.md](docs/PRIOR_ART.md).
- **[Sefirah](https://github.com/shrimqy/Sefirah)** and KDE Connect for the look of a modern device-sync utility (visual direction only, no code).
- **[Tailscale](https://tailscale.com)** for the private network that makes direct device addressing safe.

Thanks to everyone who maintains those projects.

## Roadmap

Designed for, deliberately not built yet: file transfer via Taildrop, searchable clipboard history, and more devices per group. See [ARCHITECTURE.md](ARCHITECTURE.md#12-future-scope-designed-for-not-built).

## License

Licensed under the Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

## Contact

Questions and ideas: [GitHub Discussions](https://github.com/Arora-Sir/CopyClip/discussions). Bugs and feature requests: [GitHub Issues](https://github.com/Arora-Sir/CopyClip/issues). Private matters and security reports: contact@mohitarora.me. See [SECURITY.md](SECURITY.md).
