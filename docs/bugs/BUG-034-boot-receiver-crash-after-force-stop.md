# BUG-034: The Android app crashes when woken after a force stop while Shizuku is not running

## Status
CLOSED on 2026-12-29. The maintainer asked for the bug to be closed once repeated tests on devices and emulators passed. Long everyday use has not been observed.

## Severity
Low. It affects only the optional app in `android_app/`. It needs a force stop, then a wake while Shizuku is not running.

## Symptom
The app process dies as soon as something wakes the app.

## Evidence
On the emulator `a17` with Shizuku stopped, the app was force stopped and then woken through its content provider. The build of 19 November and the first build with the BUG-030 fix both crashed the same way.

```
Unable to start receiver com.mohitarora.copyclip.service.BootReceiver
Caused by: android.app.ForegroundServiceStartNotAllowedException: startForegroundService() not allowed
```

The system log showed `Background started FGS: Disallowed` with `tempAllowListReason:<null>`.

## Cause
`BootReceiver` called `startForegroundService` with no guard. Android 15 and newer send `BOOT_COMPLETED` again when an app leaves the force stopped state, and on the emulator that broadcast carried no background start exemption.

The BUG-030 checks on the phone and the tablet did not show this because Shizuku was running on both. With Shizuku running, the same wake was allowed with `code:SHELL`, a 30 second temporary allowlist set by the shell user. This was measured on the emulator and on the tablet.

## Fix
`BootReceiver` catches the refusal and logs one warning. The sync service starts the next time the app is opened.

## Verification
On the same emulator with Shizuku stopped, the fixed build was woken the same way. The system refused the start, the app logged `Android refused the foreground service start`, the process stayed alive and the crash buffer stayed empty. A real reboot of the emulator then started the service normally.

With Shizuku stopped, the app was also force stopped and then opened from its launcher icon. The start was allowed because the app was in front (`code:PROC_STATE_TOP`). The service ran in the foreground and the crash buffer stayed empty.

## Closing tests
On an emulator running Android 16 with Shizuku off, 20 force stop and wake cycles had the start refused and logged 20 times. The app process stayed alive each time and no crash was recorded.

## Roll back
Revert the commit that carries this fix.
