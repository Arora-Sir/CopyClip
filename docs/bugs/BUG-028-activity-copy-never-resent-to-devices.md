# BUG-028: Copying a clip from Activity never reached the other devices

## Status
CLOSED 2026-12-08. Checked on the installed Rust app with text and with a picture.

Earlier status:
FIXED IN CODE on 2026-12-07 and checked on the owner's hub with a unique test text. OPEN until the owner confirms it in everyday use.

## Severity
Low to medium. Nothing was lost, but "Copy again to refresh" did not do what its description says for the most obvious way to copy a clip again.

## Symptom
Pressing the copy button on a row in Overview or Activity put the clip on this PC's clipboard, and nothing reached the phone, the tablet or the Pixel, with "Copy again to refresh" ticked in Settings.

## Cause
`LaptopNode::copy_text` and `copy_file` marked the write as the app's own so the clipboard watcher would not read it back, and never handed the clip to the hub. The comment said a person asked for it, so it is not synced anywhere. That rule came from the Python hub and contradicts the setting text and the API contract, which call it a local copy. The in-memory node used by the black-box tier did route it, so no test saw the difference.

## Evidence
Before the fix, on the installed 4.0.0-alpha.1 hub, a unique test text was copied, delivered to the devices, copied again from Activity after 3 seconds, and no new event appeared for 6 seconds. After the fix the same steps produced a new event, "local re-copy ... refreshing mesh", delivered to the Pixel and the phone and mirrored to the tablet. The check writes a unique text to the clipboard, waits for its Activity row, copies the row through `POST /api/activity/<id>/copy` and looks for a new event with the same preview. It was a one off script and is not in the repository, because it changes the real clipboard.

## Fix
After the write, the clip is handed to the hub as a local copy, and the own write stamp still stops the watcher reading it twice. The hub's existing re-copy rule decides whether it is resent, so the setting works as described.

## Limits
- With "Copy again to refresh" off, the copy stays on this PC, as the setting says.
- A picture copied again within 15 seconds of its first send is not resent, and text within 0.3 seconds. These are the hub's existing guards.
- Pictures are not saved a second time.

## Not verified
- A picture copied from Activity on the real hub. Only text was checked.
