# BUG-031: The Android app crashes with ConcurrentModificationException while binding Shizuku

## Status
CLOSED on 2026-12-29. The maintainer asked for the bug to be closed once repeated tests on devices and emulators passed. Long everyday use has not been observed.

## Severity
Medium. It crashed the app on the Pixel.

## Symptom
The app process died and restarted on its own.

## Evidence
The Pixel's drop box held this crash at 07:44:16 on 29 December 2026.

```
java.util.ConcurrentModificationException
    at java.util.HashMap$KeyIterator.next
    at rikka.shizuku.ShizukuServiceConnection.lambda$connected$0$rikka-shizuku-ShizukuServiceConnection(ShizukuServiceConnection.java:50)
```

The system log of the restarted app showed `Found existing service record` every 4 seconds.

## Cause
Shizuku API 13.1.5 keeps the callbacks of a user service in a plain `HashSet` and walks it on the main thread. The app called `bindUserService` from its poll thread with a new `ServiceConnection` each time, so the set grew and could change during the walk.

On the Pixel the repeat came from BUG-033. The installed APK had no helper file, so every bridge start failed and the app bound again 4 seconds later. That last link is inferred, because the old code swallowed the error. The missing file, the saved key and the 4 second rebind were all measured.

## Fix
`ShizukuManager` uses one `ServiceConnection` object and binds only on the main thread. Adding the same object again does not change the set. A failed bridge start now logs a warning.

## Verification
On the emulator `a17` with Shizuku running as shell, a temporary delay in both the old and the new code made the binds overlap. The old code made 5 bind calls with 5 connection objects and crashed with `ConcurrentModificationException` at `ShizukuServiceConnection.java:50`, the line in the Pixel trace. The new code made 5 bind calls with 1 connection object and did not crash. A second run gave the same split, with 10 connection objects and a crash for the old code and 1 object and no crash for the new code.

The normal path was checked on the same emulator with the final build and a throwaway key. The handshake, `PING`, `SET` and `GET` over `adb forward` returned the same text. Shizuku was then killed and started again. The app stayed up, bound again and passed the same round trip.

## Closing tests
On an emulator running Android 16, 20 force stop and wake cycles with Shizuku permitted each started one new helper and reopened the port, with never more than one helper at a time. Shizuku was then killed and started again five times and the bridge came back each time in the same app process. No crash was recorded and the round trip passed after both stages.

## Roll back
Revert the commit that carries this fix.
