# Quirks a port must keep

Every row is a workaround that exists because a real failure was measured. A port that drops one brings the bug back. Constants are the values at HEAD, cited by file and symbol.

## Windows clipboard

| Quirk | What to reproduce | Where | Bug |
| --- | --- | --- | --- |
| OpenClipboard fails while another app holds it | 12 attempts, sleep `0.02 * (1 + i * 0.5)` s between them, then `ClipboardBusy` | `winclip._Opened` | BUG-002 |
| Our own threads race each other | One process-wide re-entrant lock around every open | `winclip._ACCESS_LOCK` | BUG-002 |
| A NULL owner makes later calls fail | Open with the watcher window as owner once it exists | `winclip._owner_hwnd` | BUG-002 |
| A write fails half way (EmptyClipboard returns 1418 after a good open) | Retry the whole open, empty, set, close sequence, 4 attempts, sleep `0.05 * (i + 1)` s. Retry only on error 0, 5 or 1418 and on ClipboardBusy, raise anything else | `winclip._write_retrying`, `_TRANSIENT` | BUG-002 |
| CF_UNICODETEXT is listed but GetClipboardData returns NULL for a few ms after a write | Up to 4 retries 30 ms apart, each with a fresh open. Measured 11 misses in 800 cycles before, 0 in 1,200 after | `winclip.read_text`, `_READ_NULL_RETRIES` | 2026-11-18 measurement |
| Text block size is approximate | Read the whole block, decode UTF-16LE with replacement, cut at the first NUL. Size 0 is empty text | `winclip.read_text` | |
| A text clip may also carry an image format | Read text first, image only when there is no text | `WindowsNode._read` | |
| Image source format | Prefer registered PNG, then JFIF, then GIF (original bytes), then CF_DIBV5, then CF_DIB converted to PNG | `winclip.read_image` | |
| Chromium and Electron stall several seconds synthesising CF_DIB on paste | Write CF_DIBV5 and CF_DIB together, plus the original bytes under PNG, JFIF or GIF | `winclip.write_image` | BUG-017 |
| Alpha lost on paste | DIBV5 with BI_BITFIELDS and an explicit alpha mask 0xFF000000, LCS_sRGB, LCS_GM_IMAGES | `winimage.png_to_dibv5` | |
| Large synced images evict Win+V history | `CanIncludeInClipboardHistory` = DWORD 0 on synced images when `screenshot_exclude_from_history` is on | `winclip.write_image` | BUG-005 |
| Passwords in Win+V and the cloud clipboard | Sensitive text sets `CanIncludeInClipboardHistory` = 0 and `CanUploadToCloudClipboard` = 0 | `winclip.write_text_sensitive` | BUG-013 |
| Wiping a password left a blank Win+V tile | Wipe with EmptyClipboard alone, no SetClipboardData | `winclip.clear_clipboard` | BUG-013 |
| Sensitive wipe raced a newer copy | Arm the wipe with the sequence number after the write. Wipe only if the sequence is unchanged. A new local copy or any later write cancels the timer | `WindowsNode._wipe_sensitive`, `WindowsNode.write` | BUG-013 |
| Our own writes echo back through the watcher | Record `GetClipboardSequenceNumber` after every write and skip the next change if it matches | `WindowsNode._own_write_seq`, `_on_change` | |
| Change notifications can be missed | AddClipboardFormatListener plus a 1,000 ms WM_TIMER that compares sequence numbers. If the window cannot be created, poll every 0.15 s | `winclip.ClipboardWatcher` | |
| The listener window has a NULL parent, not HWND_MESSAGE | Kept as is, never measured as a problem. A message-only window is the documented form | `ClipboardWatcher._run_listener` | open |
| COM is per thread | CoInitializeEx(COINIT_APARTMENTTHREADED) once on every thread that decodes, tracked per thread | `winimage._ensure_com` | BUG-004 |
| Own-write suppression needs stable bytes | PNG encoder is deterministic: filter 0 on every row, zlib level 6, colour type 6 (or 2 for 24-bit sources) | `winimage.png_from_bgra` | |
| DIB variants | Only 24 and 32 bpp. A 40-byte header with BI_BITFIELDS has 12 bytes of masks before the pixels. Rows pad to 4 bytes. Negative height is top-down | `winimage.dib_to_png` | |

## This PC's files

| Quirk | What to reproduce | Where |
| --- | --- | --- |
| Screenshot backup names | `Screenshot YYYY-MM-DD HHMMSS.<ext>`, then ` (2)`, ` (3)` on collision. Extension from the MIME (`.jpg`, `.gif`, `.bmp`, `.webp`, else `.png`) | `WindowsNode._maybe_save_screenshot` |
| Windows fires two changes for one snip | Skip saving the same hash again within 20 s, and for as long as the file saved for it still exists (BUG-035) | `WindowsNode._screenshot_dedup`, `Saver::save_screenshot` |
| Samsung's preview thumbnail saved beside the real shot | Delete a file saved within 8 s that was under 60,000 bytes when the new image is more than 3 times larger | `WindowsNode._maybe_save_screenshot` |
| Device re-saves a screenshot with Exif | Replace the file saved within 8 s for the same device with the version that has capture metadata | `WindowsNode.replace_last_screenshot`, `Hub._is_resaved_image` |
| Folder per device | Custom `device_screenshot_paths[name]`, else `<dir>/<name>` when `screenshot_device_subfolders`, else `<dir>` | `WindowsNode._maybe_save_screenshot` |
| Camera photos | `Photo YYYY-MM-DD HHMMSS_<device>.<ext>` in `camera_backup_dir` or `<screenshot dir>/Camera`, only when a screenshot folder is set | `WindowsNode._save_camera_photo` |
| Explorer does not refresh | SHChangeNotify(SHCNE_CREATE or SHCNE_DELETE, SHCNF_PATHW) after each file | `windows_node._notify_shell` |
| Activity needs the saved file | Remember the last 80 saved paths by hash | `WindowsNode._remember_saved` |

## This PC's process

| Quirk | What to reproduce | Where |
| --- | --- | --- |
| The window library exits the process at Windows shutdown, after its Exit event | Run the shutdown steps inside that event, once. Code after the event loop is not reached | `gui::run`, `daemon::run` (BUG-036) |

## Routing (hub)

| Quirk | Constant | Where | Bug |
| --- | --- | --- | --- |
| Samsung puts a small preview on the clipboard near a screenshot | Images under 60,000 bytes with known dimensions wait 2.5 s. Dropped if a picture of the same shape (aspect within 2 percent), at least twice the area and more than twice the bytes follows from the same device. A preview arriving up to 6 s after the full picture is dropped at once | `Hub._preview_gate`, `PREVIEW_*` | BUG-006, BUG-024 |
| Same screenshot saved twice with different JPEG bytes | Same device, same dimensions, size within 2 percent, within 4 s: skip as a re-save | `Hub._is_resaved_image`, `RESAVE_*` | BUG-023 |
| Re-copying the same text should sync again | After 0.3 s a holder announcing the same hash is a re-copy. Images need 15 s, because Samsung bumps the stamp when it is read | `Hub.on_clip`, `on_descriptor`, `IMAGE_RECOPY_GUARD_S` | |
| One copy shows up three times | Dedup per (hash, node), TTL from first sighting (default 90 s), at most 512 entries with oldest dropped first | `core/dedup.py` `RecentClips` | |
| A restart dropped the next device clip | Persist the last hash per device. The first clip after a fresh connect is a baseline unless it differs from the stored hash or `adopt_on_connect` is on | `Hub.on_clip`, `core/baseline_store.py` | BUG-008 |
| Origin label for a clip read on the representative but copied on its sibling | If a STAMP from another member of the same domain arrived within 6 s, show `<stamp node> (via <source>)` | `Hub.on_clip` | |
| Domain targets that fail | Queue once at the domain level, never at the node level, so a retry re-elects the representative | `Hub._deliver_to_domain` | |
| A waiting clip must not replace a newer one | A new copy empties the outbox before it is routed. A late report of an old clip is not new and leaves it alone | `Hub.on_clip` | BUG-037 |
| Outbox holds one item per target | A newer put replaces the older one. Same hash put twice does not rewrite the file. Sensitive payloads never reach disk. Images go to `state/outbox/<key>.bin` sidecars | `core/outbox.py` | |
| Continuity health | A probe after each real write to a representative. 8 s grace. 3 misses in a row switch to writing every member, any confirmation switches back | `domains/sync_domain.py` | |
| The clipboard is refused for minutes at a time, seen with the PC locked | Before retrying a write queued for this PC, open the clipboard once and wait if it does not open. A full try blocks the router for about 4 s, longer than the 2 s tick, so retries pile up ahead of new clips | `Hub::drain_outbox`, `clipboard::can_open` | BUG-035 |

## Devices (PC side)

| Quirk | Constant | Where | Bug |
| --- | --- | --- | --- |
| adb rewrites newlines inside a PTY | `adb shell -T` | `AdbTransport.start` | |
| Orphaned helpers keep polling after a dropped connection | `pkill -f` the helper class and the legacy class before every start | `AdbTransport.start` | BUG-016 |
| Pushing the dex on every connect is slow | Push only when `stat -c %s` differs from the local size | `AdbTransport._push_dex` | |
| Console windows flash | Every adb call uses CREATE_NO_WINDOW | `adb_transport._NO_WINDOW` | |
| Reconnect storms | Backoff doubles from `reconnect_min_s` to `reconnect_max_s`, and to 120 s after 5 failures in a row. The first 3 failures log at WARNING, then one INFO line every 30 minutes | `AndroidNode._supervise` | BUG-019 |
| Half-open channels never reach EOF | PING after `idle_ping_s` of silence, dead 30 s later | `AndroidNode._pump` | |
| on_connect could deadlock the pump | Run the hub's on_connect on its own thread | `AndroidNode._supervise` | |
| A disconnected node must not remember an unsent mode | Record `MODE` only after it was sent | `AndroidNode.set_mode` | |
| Abandoned inbound image | Drop after 30 s without a chunk | `AndroidNode._INBOUND_STALE_S` | |

## Quirks that stay in Java

These live in `android/ClipBridge.java` and do not change with the hub: the Android 10 PrintStream crash (BUG-009), Samsung SEF trailers on JPEGs (BUG-010), the screenshot traversal storm (BUG-012), long screenshot re-arm (BUG-014), deletion re-sync (BUG-015), the held image DESC around screenshots (BUG-006), the sensitive flag and on-device wipe, and transcoding HEIC to PNG on capture.

## Quirks that go away

- BUG-018, the Tk dashboard crashing the tray. The dashboard is not ported.
- BUG-025, a lingering Brave process swallowing the window launch. The Tauri window is created in process, with no browser discovery and no profiles.
- BUG-022's multiple windows. Tauri focuses the window with the same label instead of creating another.
- The pythonw parts of BUG-019 and BUG-023 (no stdout, faulthandler). Rust uses a panic hook that writes to the log and `crash.log`.

## Still open

- BUG-021, CRLF and LF hash differently. Low, no bounce measured.
- Which process holds the clipboard during the 1418 errors is unknown.
- Error 5 during writes is treated as transient without a measured cause.
- ClipBridge writes the CONF it receives, including `key_hex`, to `/data/local/tmp/copyclip_conf.json`. It was 0666 until 2026-11-27 and is now 0600 for the shell user (written through a locked temp file), so ordinary apps cannot read or rewrite the key. A fresh companion app install no longer picks the key up from it. The Rust hub needs no change for this, because the device writes the file.
