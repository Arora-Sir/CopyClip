# BUG-036: A Windows restart was logged as a crash

**Status:** OPEN. Fixed on 2026-12-30, released in 4.0.1 and checked both ways with a throwaway instance. Not yet seen across a real restart of this PC.

## What happened

After a Windows restart the next start logged `the previous run ended without a clean shutdown (crash, kill or power loss)`.

## Measured

| Event | Evidence |
| :--- | :--- |
| Windows restart on 2026-12-30 | Requested at 11:59:16 and shut down cleanly at 12:00:11, both in the Windows event log |
| CopyClip's next start | 12:12:26, with the warning above |
| The same warning on 2026-12-27 and 2026-12-28 | Correct both times, Windows recorded an unexpected shutdown (event 6008) |

## Cause

The window library, tao 0.37.3, answers `WM_ENDSESSION` by sending its Exit event and then calling `std::process::exit`. CopyClip did its shutdown work after the event loop returned, which this path never reaches. So the hub was not stopped, `control.json` stayed and `running.marker` stayed. The next start read the marker as a crash.

## Fix

The shutdown steps are one closure in `rust/app/src/daemon.rs` that runs once. The window runs it inside the Exit event. The daemon runs it after the loop returns, which covers Quit, Restart and headless runs.

## Test

`tests/test_rust_session_end.py` starts an instance with its own name and temp folders, sends `WM_QUERYENDSESSION` and `WM_ENDSESSION` to its windows as Windows does, and expects no marker afterwards. Before the fix the instance exited with code 0, logged no clean shutdown and left the marker.

## Still to confirm

Restart the PC with a build that has the fix. The next start should log no warning.
