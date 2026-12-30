# CopyClip bug tracker

Open issues live here as markdown, one file per bug, so the current state of the system is
written down rather than remembered. A bug stays **OPEN** until the maintainer confirms it is fixed
in real use, not merely when a test passes.

## Status

| ID | Title | Severity | Status |
| :--- | :--- | :--- | :--- |
| [BUG-001](BUG-001-clipboard-toast-storm.md) | Toast storm on every copy; Link to Windows reads the clipboard despite being "off" | Medium (noise, privacy) | **CONFIRMED, fixed in real use (2026-09-03)** |
| [BUG-002](BUG-002-windows-emptyclipboard-1418.md) | `EmptyClipboard failed (err=1418)` drops the clip entirely | **High (data loss)** | **CONFIRMED, fixed in real use (2026-09-03)** |
| [BUG-003](BUG-003-duplicate-daemon-instances.md) | Two daemons run at once: every laptop copy lands on the phone twice, and log lines go missing | High | **CONFIRMED, fixed in real use (2026-09-03)** |
| [BUG-004](BUG-004-com-thread-init.md) | `CoCreateInstance` fails with `CO_E_NOTINITIALIZED` on some threads, silently dropping an incoming image | High (data loss) | **CONFIRMED, fixed in real use (2026-09-03)** |
| [BUG-005](BUG-005-duplicate-screenshot-push.md) | A screenshot re-touched in place by a background process (media scanner, thumbnail regen, ...) gets re-pushed as if it were new | Medium-High | **CONFIRMED, fixed in real use (2026-09-03)** |
| [BUG-006](BUG-006-screenshot-clipboard-preview-duplicate.md) | A companion app's clipboard accessibility service places a small preview image on the real Android clipboard at screenshot time, synced as a spurious duplicate of the real capture | Low-Medium | **CONFIRMED, fixed in real use (2026-09-03)** |
| [BUG-007](BUG-007-long-link-copy-rejected-as-non-text.md) | Copying a link (vs. plain-selected text) on the phone reports a non-standard mime (`text/x-moz-url`) the laptop doesn't recognize, so the clip is silently rejected as "non-text" and never syncs | Medium-High | **CONFIRMED, fixed in real use (2026-08-23)** |
| [BUG-008](BUG-008-restart-drops-baseline.md) | An AHK-triggered daemon restart silently drops the next phone/tablet clip as an unsynced "baseline" | High | **CONFIRMED, fixed in real use (2026-08-23)** |
| [BUG-009](BUG-009-pixel-clipbridge-printstream-crash.md) | ClipBridge crashes instantly on Android 10 (Pixel) - PrintStream constructor missing from core-oj.jar; read freeze eliminated via 30s chunk timeout | High | **CONFIRMED, fixed in real use (2026-09-03)** |
| [BUG-010](BUG-010-samsung-sef-screenshot-delay.md) | Samsung One UI SEF metadata trailers on JPEGs fail `isCompleteImage()`, causing an infinite 8-second thread freeze loop and 60-90s screenshot copy delay | High | **CONFIRMED, fixed in real use (2026-09-03)** |
| [BUG-011](BUG-011-pixel-screenshot-sync-and-sendclip.md) | Pixel 1 screenshot sync suppressed by `initScreenshotWatch` baseline race, 12s chunk ACK timeout, and SendClip clipboard limitation | High | **CONFIRMED, fixed and verified live on hardware (2026-09-03)** |
| [BUG-012](BUG-012-screenshot-traversal-storm-and-battery-drain.md) | High idle CPU and flash wear: 2,912 File.listFiles() stats/sec screenshot traversal storm, keyguard polling loop, and companion app 4s config write loop | High (battery, CPU, flash wear) | **CONFIRMED, fixed and verified live on hardware (2026-09-04)** |
| [BUG-013](BUG-013-sensitive-clip-sync-winv-blank-tile-and-timer-race.md) | Sensitive clip dropping (Google Authenticator), Win+V history blank card artifact, timer supersession race, and dashboard queue count discrepancy | High (credential sync, visual history pollution) | **CONFIRMED, fixed and verified live on hardware (2026-09-05)** |
| [BUG-014](BUG-014-samsung-long-screenshot-scroll-capture-partial-sync.md) | Samsung long screenshot (scroll capture) syncs only the initial single-page shot. The final stitched image, written under the same filename seconds later, was never re-checked | Medium-High (incomplete image sync) | **CLOSED 2026-12-09, real long screenshot confirmed** |
| [BUG-015](BUG-015-screenshot-deletion-historical-resync.md) | Deleting newest screenshot or camera photo triggers false resync of older files | Medium-High (unwanted re-sync) | **CONFIRMED, fixed and verified live on hardware (2026-10-29)** |
| [BUG-016](BUG-016-orphaned-clipbridge-duplicate-process.md) | Wireless ADB connection drops leave orphaned ClipBridge processes running on device | Medium (duplicate polling) | **CONFIRMED, fixed and verified live on hardware (2026-10-29)** |
| [BUG-017](BUG-017-dibv5-paste-synthesis-latency.md) | Single DIBV5 format write causes multi-second paste stall in Chromium and Electron desktop apps | Medium-High (10-second paste lag) | **CONFIRMED, fixed and verified live on hardware (2026-10-29)** |
| [BUG-018](BUG-018-dashboard-tcl-crash-takes-down-sync.md) | Opening the Tk dashboard crashes the whole tray process (Tcl panic, same fault offset six times), taking sync down | **High** | **CLOSED 2026-12-08** |
| [BUG-019](BUG-019-repeated-errors-flood-the-log.md) | One repeated failure writes thousands of identical tracebacks and buries real history | Medium | **CLOSED 2026-12-08** |
| [BUG-020](BUG-020-robustness-and-security-hardening-batch.md) | Fifteen robustness and security gaps from the audit and fuzzing (paused outbox loss, TCP hang, unbounded reads, PID kill) | Medium-High | **CLOSED 2026-12-08** |
| [BUG-021](BUG-021-newline-style-changes-clip-identity.md) | CRLF and LF versions of the same text hash differently | Low | **CLOSED, not to be fixed: measured both directions, no bounce (2026-12-29)** |
| [BUG-022](BUG-022-tray-click-opens-many-windows-and-white-focus-ring.md) | Tray click opened several windows, the window ran inside the daily browser, and a white focus ring framed the content | Medium | **CLOSED 2026-12-08** |
| [BUG-023](BUG-023-screenshot-resave-twin-and-silent-exits.md) | One screenshot arrived twice with different bytes, and the daemon could exit without a trace | Medium | **CLOSED 2026-12-08** |
| [BUG-024](BUG-024-logs-screen-scroll-jump-and-preview-clips.md) | Logs screen jumped on open, startup warning top right, small preview images synced as clips | Low | **CLOSED 2026-12-08** |
| [BUG-025](BUG-025-tray-window-takes-up-to-26-seconds-to-open.md) | Tray click sometimes needed 16 to 26 s to show the window: a lingering Brave process swallowed the launch and the launcher waited out a fixed 12 s per browser | Medium | **CLOSED 2026-12-08** |
| [BUG-026](BUG-026-push-and-stream-handshake-never-checked-the-server.md) | The push and direct-stream handshakes let the server skip proving the key, so a rogue listener could receive a clip | Medium (security) | **FIXED, verified live on phone, tablet (2026-11-25) and Pixel (2026-12-05)** |
| [BUG-028](BUG-028-activity-copy-never-resent-to-devices.md) | The copy button in Overview and Activity put the clip on this PC only and never resent it to the devices, even with Copy again to refresh on | Low | **CLOSED 2026-12-08** |
| [BUG-027](BUG-027-reconnect-catch-up-read-counted-as-a-re-copy.md) | The clip a device re-reports after a reconnect counted as a re-copy and could overwrite a newer laptop clip | Medium | **FIXED, confirmed in real use 2026-12-04 (0 re-copies in 11 reconnects and 52 unlocks)** |
| [BUG-029](BUG-029-window-opens-empty-before-the-page-paints.md) | The window and flyout appeared empty and see-through for a second or more before the interface was drawn | Low | **FIXED IN CODE, checked on the installed hub, OPEN until everyday use** |
| [BUG-030](BUG-030-android15-boot-crash.md) | The Android app crashed after every boot on Android 15 and newer | Medium | **CLOSED on tests (2026-12-29), passed one phone restart, long everyday use not observed** |
| [BUG-031](BUG-031-shizuku-rebind-race-crash.md) | The Android app crashed with ConcurrentModificationException while binding Shizuku | Medium | **CLOSED on tests (2026-12-29), long everyday use not observed** |
| [BUG-032](BUG-032-root-shizuku-user-service.md) | With a root Shizuku the app kept a root process and logged a refusal every 4 seconds | Medium | **CLOSED on tests (2026-12-29), long everyday use not observed** |
| [BUG-033](BUG-033-apk-built-without-helper.md) | The app could be built with no ClipBridge helper, or with a stale one | Medium | **CLOSED on tests (2026-12-29), long everyday use not observed** |
| [BUG-034](BUG-034-boot-receiver-crash-after-force-stop.md) | The Android app crashed when woken after a force stop while Shizuku was not running | Low | **CLOSED on tests (2026-12-29), long everyday use not observed** |
| [BUG-035](BUG-035-locked-pc-saves-the-same-screenshot-again-and-again.md) | While the PC was locked, one screenshot was saved again every 20 seconds and syncs to other devices ran late | Medium (disk and log growth, delayed sync) | **OPEN, fixed in 4.0.1, not yet confirmed by locking the PC** |
| [BUG-036](BUG-036-windows-restart-logged-as-a-crash.md) | A Windows restart was logged as a crash at the next start | Low (false warning, shutdown steps skipped) | **OPEN, fixed in 4.0.1, not yet seen across a real restart** |
| [BUG-037](BUG-037-older-waiting-clip-lands-on-top-of-a-newer-one.md) | A clip still waiting to be written could later replace a newer one | Medium (the newest copy was lost) | **OPEN, fixed in 4.0.1, not yet seen in real use** |

## Companion files


- **[DEVICE-STATE.md](DEVICE-STATE.md)**: measured baseline of both devices: settings,
  package enabled-states, `appops` clipboard permissions, running cross-device services.
  Regenerate with `python tools\device_audit.py`. It is read-only and safe to run any time.
- **[SPIKE-IMAGE-CLIPBOARD.md](SPIKE-IMAGE-CLIPBOARD.md)**: Phase 0 device spike for image
  clipboard sync: proves `FakeContext` + `MediaStore` insert + `setPrimaryClip` works under
  `app_process` as shell UID, with two real bugs found and fixed in the ported scrcpy code.
  Two sub-questions (visual paste confirmation, reading a third-party app's clip URI) are
  **OPEN, awaiting confirmation in real use**, same convention as the bugs below.
- **[SPIKE-PIXEL-ACCESSIBILITY.md](SPIKE-PIXEL-ACCESSIBILITY.md)**: tested whether an enabled
  `AccessibilityService` unlocks background clipboard reads on the pixel's Android 10, the
  premise the planned pixel fallback tier depended on. **Measured false**: Android's own
  `ClipboardService` log shows a strict focus-or-system-service check with no accessibility
  exemption, denying CopyClip and three unrelated apps (including a Google system app)
  identically. Plausibly explains, via the same root cause, why Sefirah's own pixel -> laptop
  direction has never worked either. **Follow-up (2026-09-01), same file**: also measured
  that the plain clipboard-change *listener* never fires in the background at all on this
  device, a stronger, separate negative result (not just "reads get denied", "you never even
  find out a change happened"). Item E's code (`ClipAccessibilityService`, the listener,
  its manifest entry) was removed outright as a result, not kept around, there is no
  mechanism left to build on for this Android version. Closed, not blocked.
- **[SPIKE-RUST-SHELL.md](SPIKE-RUST-SHELL.md)**: what the Rust hub and its Tauri window have been measured to do (clipboard, live sync on both Samsung devices, window memory, single instance) and what is still unmeasured before a go or no-go (1,200-cycle clipboard loop, Narrator, high contrast, DPI, idle baseline).
- **[SPIKE-ANDROID-USERSERVICE.md](SPIKE-ANDROID-USERSERVICE.md)**, the mechanism itself:
  a real Android app (`android_app/`) can run ClipBridge via a Shizuku `UserService` that
  spawns the same unmodified `clipbridge.dex` and speaks the existing TCP protocol, instead
  of `adb shell app_process`. Confirmed live, automatic, both directions, on phone and tab.
  **Since walked back off phone and tab the same day** (see ARCHITECTURE.md §8, "The
  installed app was walked back off phone/tab"): the reboot-survival concern that motivated
  it there turned out to already be solved by plain `adb`, so the mechanism this spike
  proved is now used only where it's actually needed, `pixel`, whose Shizuku only ever
  grants root there (see BUG below), the app-rewrite plan's phone/tab automation goal is
  superseded, not open.

## Conventions

Each bug file carries: symptom as reported, **measured** evidence (commands and their real
output, never recollection), root cause, the fix, how to verify, how to roll back, and
status.

Two rules that came out of BUG-001 and are worth keeping:

1. **Measure before concluding.** The first pass of BUG-001 misread `enabled=0` as
   "disabled" (it means DEFAULT, i.e. enabled) and a broken shell loop made every package
   look disabled. Both wrong conclusions came from not checking the raw output.
2. **Say when a root cause is inferred rather than proven.** BUG-002 fixes three real
   defects but the exact interleaving that triggered it was never reproduced, and the file
   says so.
3. **Measure content, not just events.** BUG-003's first measurement counted clipboard
   *changes* and appeared to confirm a duplicate that was really unrelated copying on the
   laptop. Counting transitions into a known content hash gave the correct answer.

Note: writeups dated before 2026-11-18 quote the on-device helper as `me.mohit.copyclip.ClipBridge`. It is now `com.mohitarora.copyclip.ClipBridge`, matching the Android app package.
