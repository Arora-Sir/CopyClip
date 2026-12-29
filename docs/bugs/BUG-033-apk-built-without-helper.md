# BUG-033: The app could be built with no ClipBridge helper, or with a stale one

## Status
CLOSED on 2026-12-29. The maintainer asked for the bug to be closed once repeated tests on devices and emulators passed. Long everyday use has not been observed.

## Severity
Medium. An app built this way can never start its bridge, and it gave no error.

## Symptom
None on screen. The app showed that sync runs through the laptop.

## Evidence
The APK installed on the Pixel had no `assets/clipbridge.dex`. In the source folder the copy was dated 18 November 2026 (43,440 bytes), while `bin/clipbridge.dex` was dated 27 November (44,232 bytes).

## Cause
The asset is ignored by git and no build step put it there. A clean clone or a second work tree built an app without it, and an old copy was packaged without complaint.

## Fix
The Gradle task `bundleClipBridge` copies `bin/clipbridge.dex` into the assets before they are merged, and stops the build with an instruction when the file is missing.

## Verification
The helper inside the new APK has the same SHA-256 as `bin/clipbridge.dex`. A copy of `android_app/` with no `bin` folder beside it was built to the asset merge step. It stopped at `bundleClipBridge` with `bin/clipbridge.dex is missing. Run android/build_dex.ps1 first.` and `BUILD FAILED`.

## Closing tests
The closing emulator runs started the bridge from the helper bundled in the APK, on Android 16 and Android 17.

## Roll back
Revert the commit that carries this fix.
