# BUG-032: With a root Shizuku the app starts a root process and logs a refusal every 4 seconds

## Status
CLOSED on 2026-12-29. The maintainer asked for the bug to be closed once repeated tests on devices and emulators passed. Long everyday use has not been observed.

## Severity
Medium. No privileged work ran, but an app process stayed running as root against the project rule, and the log filled up.

## Symptom
None on screen.

## Evidence
The Pixel's Shizuku server runs as root. `ps` showed `root ... com.mohitarora.copyclip:service`, alive for almost 7 hours. The system log held `refused: Shizuku granted uid=0, not shell (2000)` every 4 seconds.

## Cause
The app bound the user service before it looked at which user Shizuku runs as. The guard inside the service refused the privileged work, but the process itself already existed as root and stayed bound.

## Fix
The app reads `Shizuku.getUid()` first and binds only when it is 2000, the shell user. It logs `not binding` once. The guard inside the service stays as a second check.

## Verification
After the update the Pixel ran one app process and no `:service` process, logged `not binding` once, and logged no refusal once the old root process had exited. Settings survived the update, shown by an unchanged file hash. Send Clip delivered to a test receiver on the PC over `adb reverse` with a test key, and the real settings were put back afterwards.

## Closing tests
The Pixel with a root Shizuku passed 20 force stop and relaunch cycles. The service ran in the foreground every time, no `:service` process appeared, no crash was recorded and the settings file did not change.

## Roll back
Revert the commit that carries this fix.
