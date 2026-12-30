# BUG-035: While the PC was locked, one screenshot was saved again every 20 seconds

**Status:** CONFIRMED, fixed on the real PC on 2026-12-30. Released in 4.0.1.

## What happened

The PC was locked and the phone was in use, as the maintainer confirmed. From 12:42:40 to 13:02:55 every attempt to put the phone's screenshots on the PC clipboard failed with `OpenClipboard failed after 12 attempts (err=0)`. The queued image arrived at 13:02:58. The exact unlock time was not recorded.

## Measured

| Measure | Value |
| :--- | :--- |
| Failed image writes | 294 in 20 minutes, about one every 4 seconds |
| Files saved to the screenshot backup folder | 61, 44.8 MB |
| Different images among them | 3 |
| Copies of the most repeated image | 58 |
| Gap between saved copies | about 21 seconds |
| Log lines written by the retries | 232 KB |
| Delay for two phone screenshots on their way to the Pixel | 26 and 30 seconds |
| Earlier failures in the kept logs, which start 2026-12-06 | none |

At that rate an 8 hour lock would write about 1 GB of duplicate screenshots and push older history out of both log files. This figure is calculated from the 20 minutes above, not observed.

## Cause

The duplicate files are explained by the code. `Saver` in `rust/app/src/laptop.rs` kept its own `RecentClips::new(20.0)`. `save_screenshot` wrote a file whenever that window did not hold the hash, and the window runs from the first sighting. Each retry more than 20 seconds after a save wrote the same bytes again. `saved_path(sha)` already recorded the file and was not consulted there.

The retries came from `drain_outbox`, which runs on every 2 second tick and tried the queued write in full each time. A full try waits about 4 seconds before it gives up. The ticks arrived faster than the router could finish them, so new clips queued behind them and reached the other devices late. This is inferred from the code and fits the measured delays. The delay grows with the length of the lock.

The refused clipboard is caused by the locked PC. The lock test below reproduced the same error.

Both pieces of code are unchanged since 4.0.0-alpha.8.

## Fix

1. `save_screenshot` writes nothing when the file it saved for that image still exists. A deleted file is saved afresh.
2. `drain_outbox` asks the node whether a retry can work. This PC answers by opening the clipboard once, without waiting. While that fails, the queued write stays queued and nothing is logged.

Copying the same picture again later no longer makes a second file while the first one is still there.

Two tests failed before the fix and pass after it: `screenshot_already_on_disk_is_not_saved_again` and `queued_write_waits_while_the_clipboard_cannot_be_opened`. An ignored real-clipboard test, `can_open_follows_whether_the_clipboard_is_free`, checks the answer on a real PC by holding the clipboard from another thread.

## What stays

- A clip that arrives while the PC is locked is still tried once in full. It holds the router for about 4 seconds and writes a few log lines.
- The list of saved files lives in memory. A picture still queued across a restart of CopyClip can be saved once more.

## Checked in Windows Sandbox

A test window held the clipboard for 50 seconds while a phone screenshot arrived, with 4.0.0 and then with the upgrade to 4.0.1.

| Measure | 4.0.0 | 4.0.1 |
| :--- | :--- | :--- |
| Files for one screenshot | 3 after 50 seconds | 1 |
| Failed image writes | 10 | 1 |
| A second device got the next text | Not within the test | After 4.4 seconds |

## Confirmed on the real PC

The maintainer locked the PC at 16:00 on 2026-12-30 with 4.0.1 installed and unlocked it at about 16:17. Two screenshots were taken on the phone while it was locked.

| Measure | Result |
| :--- | :--- |
| Files on the PC | 2, one for each screenshot |
| Time from screenshot to file | 2.0 and 1.5 seconds |
| Failed image writes | 2, one for each screenshot, then none for the rest of the lock |
| The same screenshots on the Pixel | Within 7 seconds, while the PC was still locked |
| PC clipboard at the unlock | The waiting screenshot arrived as the PC was unlocked |

## Cleanup

The 58 extra copies were moved to the Recycle Bin on 2026-12-30. One file of each of the 3 images remains.
