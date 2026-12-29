# CopyClip: Setup Runbook

Step-by-step installation for a fresh PC and device set. For why it is built this way see [ARCHITECTURE.md](ARCHITECTURE.md), and for settings see [README.md](README.md).

Device names such as `phone` and `tab` are examples. Pick a short, lowercase name without spaces for each device. The name in CopyClip and the Android app's "Device name" field must match exactly.

## Quick checklist

1. PC, once: install Tailscale and Android platform-tools (`adb`), then run the CopyClip installer (§1).
2. For each Android device: install Tailscale in the same tailnet and note its address (§0), pair Wireless Debugging once (§2.2), add it on the Devices screen (§1.3), and copy a line of text each way.
3. If devices already mirror each other outside CopyClip (Samsung Continuity), give them the same sync group. Most setups need none.
4. Optional, only for a device that cannot reconnect after a reboot: the "Send Clip" app (§3).

When something misbehaves, open the **Logs** screen first. After a crash, `logs\crash.log` in the data folder holds the stack of every thread.

---

## What you are setting up

- **One PC** running CopyClip, which routes clips between everything else.
- **Most Android devices** need no installed app (§2). `clipbridge.dex` runs under the shell UID over a plain `adb` pipe, started and stopped by the PC. This survives a reboot once Wireless Debugging has been paired with your network.
- **One exception** (§3): Android versions before 11 cannot keep Wireless Debugging paired across a reboot. Such a device can add an app whose only extra job is a manual "Send Clip" push. Do not use this tier unless a device fails §2 for that reason.

All devices talk over **Tailscale**. Install it and sign in to the same tailnet on every device first.

### 0. Finding a device's Tailscale IP

- On the PC, `tailscale status` lists every device with its `100.x.x.x` address.
- On the Android device, the Tailscale app shows its own address on the main screen.

Devices are addressed by this raw IP, never by a hostname.

---

## 1. Windows PC

### 1.1 Prerequisites

- Windows 11. The installer adds the WebView2 runtime if it is missing.
- Tailscale installed and connected (`tailscale ip -4` prints a `100.x.x.x` address).
- `adb` from Android platform-tools, on `PATH` or named in the `adb` setting.

### 1.2 Install

Download `CopyClip_<version>_x64-setup.exe` from the [releases page](https://github.com/Arora-Sir/CopyClip/releases), check it against the `.sha256` file next to it, and run it. It installs for your user only and needs no administrator rights. It is not code signed yet, so Windows SmartScreen shows a warning on first run.

Settings, the shared key, state and logs live in `%LOCALAPPDATA%\CopyClip`. The shared key is created on first run and is readable only by your Windows account. To bring settings over from a 3.x folder, run `CopyClip.exe --import <old CopyClip folder>` once.

Turn on **Start CopyClip when I sign in** in Settings.

### 1.3 Devices

Add each device on the **Devices** screen with its name and `<tailscale-ip>:5555`. The same entry in `config.json` looks like this:

```json
{ "name": "phone", "transport": "adb", "device": "100.64.0.11:5555", "enabled": true }
```

Keep a device enabled even if it needs a manual re-arm after a reboot. A disabled device is never contacted, while an enabled one that is briefly unreachable is retried and its clips are queued.

Group devices only if they already mirror each other outside CopyClip. CopyClip writes to one member of a group, so a device grouped by mistake receives nothing.

### 1.4 Check it

Open the CopyClip window from the tray icon, confirm each device shows as connected, then copy text on one end and paste it on the other. `CopyClip.exe --status` prints the same state in a terminal.

### 1.5 Back up your settings

Settings, then **Back up**. With a password the file is encrypted and includes the shared key, so a new PC can talk to your devices straight away.

### 1.6 Optional: an outside watchdog

CopyClip restarts its own worker process after a crash. If you also run a tool that restarts the whole app, and that tool runs elevated, have it start CopyClip through `explorer.exe` so CopyClip runs as your normal user.

---

## 2. Android device, the common case (no app)

### 2.1 Build the on-device bridge

The installer ships this helper already. Build it yourself only after editing `ClipBridge.java`:

```powershell
powershell -File android\build_dex.ps1
```

### 2.2 Pair Wireless Debugging once

This is what makes the connection survive a reboot without an app or root. With the device
on USB:

```bash
adb -d tcpip 5555
```

Then, on the device, Settings, Developer options, Wireless debugging, turn it on and pair
with this network. If Developer options isn't visible: Settings, About phone, tap "Build
number" 7 times. Once paired, a real reboot has been confirmed (2026-08-31) to bring wireless
adb back within about 5 minutes on its own, no cable, no app, needed again. This needs
doing once per device, not once per setup.

**If the device is pre-Android-11, this pairing won't survive a reboot** (that OS feature
doesn't exist yet on it), and it'll need `adb -d tcpip 5555` re-armed over USB after every
cold start instead. **Use this section anyway, don't skip to §3**, confirmed 2026-09-01 on
exactly this kind of device: everything else here works identically, the manual re-arm is
the only real difference. Plan for needing it every time; a clean reboot test the same day
saw wireless adb come back on its own with no re-arm run by anyone, cause still not
identified (a MacroDroid task was suspected and ruled out directly with the device's owner,
see ARCHITECTURE.md §8 for what's still an open candidate), so treat that as a possible
bonus, not something to rely on.
A tiny double-click `.bat` wrapping `adb -d tcpip 5555` then `adb connect <ip>:5555` makes
that one step painless on the times it is needed, keep it wherever you keep this
device's other tools, it doesn't need to live in this repo.

### 2.3 Add it in CopyClip (§1.3) and verify

Use `"enabled": true` regardless of whether this device can survive a reboot unattended,
`enabled: false` means "don't even try", which is worse than just letting the daemon's own
reconnect backoff (ARCHITECTURE.md §6.7) handle a device that's briefly unreachable, exactly
like it already does for any device that's merely offline. The Devices screen
should list it as connected. Copy something on each end and confirm it appears on the other.
Nothing to install on the device itself, ever.

**What actually happens while this device is unreachable** (e.g. between a reboot and
re-arming it), if it also has a separate tool like Sefirah paired to the laptop: copies
*from* other devices still arrive, but not through this daemon, the content reaches the
laptop first through this daemon's own already-working link to whatever device it came
from, then the separate tool relays it onward from the laptop's own clipboard as an
independent second hop. Copies *from* this device have no such fallback: nothing else in
this setup can complete that direction, only this daemon can, so a manual push (§3.4) is
the only way out until it's reachable again. Confirmed live 2026-09-01, see ARCHITECTURE.md
§2's own update note for the full breakdown.

### 2.4 Samsung One UI & Pixel Quirks & Recovery Runbook

**1. Samsung Wi-Fi Power Savings & Port 5555 Refusal (10061):**
On Samsung Galaxy S24 Ultra and Tab S10 Ultra, One UI's aggressive battery management can pause
the Wireless Debugging listening socket on port 5555 when the screen turns off and locks.
When this happens, the daemon log will record:
```
WARNING copyclip.node.android: [phone] connect failed: adb connect 100.64.0.11:5555 failed:
'cannot connect to 100.64.0.11:5555: No connection could be made because the target machine
actively refused it. (10061)'
```
**Quick Recovery:**
Wake or unlock the phone screen, or run the following quick refresh command from PowerShell:
```powershell
adb disconnect 100.64.0.11:5555; Start-Sleep 1; adb connect 100.64.0.11:5555
```
The daemon detects the live connection within seconds, recovers state, and catches up any clips
copied in the interim.

**2. OEM Screenshot Storage Directory Variations:**
Different Android manufacturers store screenshots in different paths:
- **Samsung One UI (S24 Ultra, Tab S10 Ultra):** `/sdcard/DCIM/Screenshots/`
- **Stock Android / Google Pixel (Pixel 1) / AOSP:** `/sdcard/Pictures/Screenshots/`
`ClipBridge.java` checks both paths via `SCREENSHOT_DIRS` on every poll tick, so no manual
path configuration is required.

**3. Samsung SEF Screenshot Metadata:**
Samsung screenshots contain trailing Samsung Extended Format metadata ending in `SEFT`.
`ClipBridge.dex` validates these in-memory in under 1 ms, syncing captures to the laptop's
`Temporary Screenshots/` folder in ~842 ms.

---

## 3. Optional extra: "Send Clip" manual push (any device, but built for one that fails §2)

Not a replacement for §2, an addition on top of it. Do §2 first regardless, even for a
device with no reboot survival, then come here only if you also want a one-tap manual push
that works without needing this device to be currently re-armed/reachable at all, useful
specifically for the moments a pre-Android-11 device hasn't been USB-re-armed since its
last reboot yet.

### 3.1 Install and pair Shizuku

1. Install Shizuku from the Play Store (or F-Droid).
2. Pair it via Wireless debugging the same way as §2.2, then start the Shizuku service from
   within the app.
3. **Check whether Shizuku itself is offering root or shell mode.** If it's rooted (Magisk),
   the app's automatic background bridge will correctly refuse to use it, see
   [ARCHITECTURE.md](ARCHITECTURE.md), this project never runs privileged code as root. That's
   expected on some devices, not a bug, skip straight to §3.3 (manual push still works fine
   without the automatic bridge).

### 3.2 Install the CopyClip app

Build the APK (`android_app/`, package `com.mohitarora.copyclip`). The build copies `bin\clipbridge.dex` into the app and stops if that file is missing, so run `.\android\build_dex.ps1` first.

```powershell
cd android_app
.\gradlew.bat assembleDebug
```

Output: `android_app\app\build\outputs\apk\debug\app-debug.apk`. Install it:

```bash
adb install -r android_app\app\build\outputs\apk\debug\app-debug.apk
```

**If the build fails with a Kotlin/JDK version error** (`IllegalArgumentException` parsing a
JDK version), a newer system-wide JDK is shadowing the one this toolchain expects.
`android_app\gradle.properties` already pins `org.gradle.java.home` to Android Studio's own
bundled JDK for exactly this reason, if that path doesn't exist on this machine, point it at
any JDK 21 install instead (JDK 25+ is currently too new for this project's Kotlin compiler
version).

### 3.3 Configure the app

Open CopyClip. In the **Pairing** card, fill in all four fields, then tap **Save**:

- **Shared key (hex)**: shown in CopyClip under Settings, Shared key.
- **Port**: this device's own bridge listen port (default `8386`, fine to leave as-is unless
  it collides with something else on this device).
- **Hub address**: the laptop's Tailscale IP (§0).
- **Device name**: must match this device's name in CopyClip (§1.3)
  exactly, case-sensitive.

If Shizuku offered shell mode (§3.1), also grant it access when prompted after saving.

### 3.4 "Send Clip" (this device to everyone else)

A **Send Clip** button lives both in-app and as an action on the persistent notification.
Tapping it reads this device's current clipboard, text or a PNG/JPEG/GIF/BMP/WEBP image
(works with zero special permission, being genuinely in focus is the one exemption
Android's background-clipboard restriction always grants), and pushes it straight into the
laptop's routing pipeline, same dedup/domain-awareness as an automatic sync. Requires
§3.5's firewall rule and §3.3 fully filled in. Sent as one frame, not chunked, fine for a
normal screenshot, an unrecognized image format is reported as a failure rather than
silently converted.

### 3.5 Firewall rule for "Send Clip"

Once, on the laptop, regardless of how many §3-tier devices there are. The laptop has
otherwise never needed to *accept* an inbound connection for CopyClip, every other path has
the hub dialing out, so Windows Firewall blocks this one by default, silently (the device
sees a timeout, not a clear rejection). Run **as Administrator**:

```powershell
New-NetFirewallRule -DisplayName "CopyClip Send-Clip inbound" -Direction Inbound -Protocol TCP -LocalPort 8387 -Action Allow
```

### 3.6 The app's own automatic bridge (separate from §2, usually not worth relying on)

The app's own Shizuku-hosted background bridge only works if Shizuku offered shell mode
(§3.1); on a rooted Shizuku it stays off by design, permanently, no amount of re-arming
fixes that. Even when Shizuku *is* shell mode, prefer §2 for this device's actual automatic
sync, it's simpler (no app dependency) and already proven, this bridge exists mainly as a
historical first attempt. Restarting it after reboot needs Shizuku manually reopened with
the device on USB (`adb -d tcpip 5555` after Shizuku is running), the same physical step §2
already needs anyway for a device without persistent pairing, so there's no *extra* cost to
also having it running if it happens to work on your device, just don't depend on it being
the only thing keeping sync alive.

---

## Security notes

- `copyclip.key`'s raw bytes are the one secret §3's tier depends on. On the Android app
  it's stored in ordinary `Context.MODE_PRIVATE` SharedPreferences, genuinely private on a
  non-rooted device (enforced by the OS's own per-app sandboxing, not just a promise), but
  **readable by root** on any device that has it, same as any other app's private data. A
  leaked key alone isn't enough to do anything: whoever has it also needs live access to your
  Tailscale mesh, since payload transport is already inside Tailscale's own encrypted tunnel
  and the HMAC layer is authentication/integrity on top of that, not the only barrier. If a
  key is ever suspected compromised, use Rotate key in Settings and paste the new one on every
  device that uses it.
- §2 (the common case, no app) has no shared key at all, its security comes entirely from
  Tailscale's own tunnel and adb's own RSA-key authorization, exactly as before this project
  existed, see [ARCHITECTURE.md §9](ARCHITECTURE.md#9-security--trust-model).
- The firewall rule in §3.5 opens exactly one TCP port, gated behind the same mutual-HMAC
  handshake the app tier always uses (docs/rust/PROTOCOL.md), an unauthenticated
  connection gets `AUTH-FAIL` and nothing else.

## Battery / background cost

§2 (the common case) has zero installed-app cost, it's the same `ClipBridge.dex` polling
workload that ran before this whole runbook existed, kept alive by the laptop's own adb
session, nothing new on the device's own battery accounting. §3's app tier runs a foreground
service (a visible low-priority notification is the trade-off) so Android's Doze/App-Standby
won't suspend it, that's the entire point of using it at all, and also its entire real cost:
the underlying poll workload is identical either way, the delta is specifically the OS no
longer being free to defer it. Not independently benchmarked in mAh; check Settings, Battery,
Battery Usage after a day of real use for actual numbers on a device that uses §3. The PC side is the same for both tiers.

## Adding a new device

1. Connect the device to your tailnet and enable Wireless Debugging on port 5555.
2. In CopyClip open **Devices**, choose **Add a device**, enter its name and address, save and restart when asked.
3. If it uses the §3 app, install it. On first connect the PC sends the key and host settings over the ADB pipe, and the app shows "Auto-configured from laptop".

## Troubleshooting

See [README.md](README.md#troubleshooting) for wire-level issues (locked device, Continuity
degraded, etc.). For anything §3/Shizuku-specific, see `docs/bugs/SPIKE-ANDROID-USERSERVICE.md`
and `docs/bugs/SPIKE-PIXEL-ACCESSIBILITY.md`.
