# BUG-030: The Android app crashes after every boot on Android 15 and newer

## Status
FIXED IN CODE on 2026-12-29 and checked on a phone, a tablet and an emulator running Android 17. OPEN until the maintainer confirms it in everyday use.

## Severity
Medium. It affects only the optional app in `android_app/`. No physical device had the app installed on Android 15 or newer when it was found.

## Symptom
`CopyClip keeps stopping` appears after a boot.

## Evidence
The shared emulator `a17` logged 22 identical crashes over 11 boots on 28 and 29 December 2026, with the build of 19 November.

```
Unable to start service com.mohitarora.copyclip.service.SyncForegroundService
Caused by: android.app.ForegroundServiceStartNotAllowedException: FGS type dataSync not allowed to start from BOOT_COMPLETED!
```

## Cause
`BootReceiver` starts `SyncForegroundService` on `BOOT_COMPLETED`, and the service declared the type `dataSync`. Apps that target Android 15 or newer may not start that type from `BOOT_COMPLETED`, and nothing caught the exception. The same type also carries a limit of 6 hours in 24, which the service did not handle, so a long running sync would have crashed too.

## Fix
The service type is now `connectedDevice`, which is not blocked at boot and has no time limit. The manifest asks for `FOREGROUND_SERVICE_CONNECTED_DEVICE` and `CHANGE_NETWORK_STATE`. `startForeground` is guarded, so a refusal logs one warning and stops the service.

## Verification
On the phone and the tablet the fixed app was installed, force stopped and then woken through its content provider with no screen. Android 15 and newer send `BOOT_COMPLETED` in that case. On both devices the service ran in the foreground with `types=0x00000010` (`connectedDevice`) and `createdFromFg=false`, and the crash buffer stayed empty. Shizuku was running on both, which matters for that wake, see BUG-034.

On the emulator `a17`, real reboots showed the three cases.

* The build of 19 November crashed twice with the `dataSync` message.
* The fixed build started the service with `code:BOOT_COMPLETED`, ran it in the foreground with `types=0x00000010` and did not crash.
* A build that declares `dataSync` again had `startForeground` refused. It logged the warning, stayed up and did not crash.

A later real reboot of the emulator with Shizuku kept off started the service from `BOOT_COMPLETED` again, about 44 seconds after the boot finished.

## Not verified
A real reboot of a physical device.

## Roll back
Revert the commit that carries this fix.
