# Control API and window contract

The daemon serves the window and a JSON API on one loopback port. The window is plain HTML and JavaScript (`ui/`), shown in a Tauri WebView2 window. Code: `rust/app/src/api.rs` (HTTP), `rust/app/src/service.rs` (logic). Black-box checks: `tests/blackbox/test_api.py` and `test_fuzz.py`.

## Binding and discovery

- Bound to `127.0.0.1` on an ephemeral port. Never on another interface.
- A token of 24 random bytes, URL-safe base64 (from the OS random source), new on every start.
- After the server starts, `<state_dir>/control.json` holds `{"port": <int>, "token": "<text>", "pid": <int>}`. It is deleted on a clean exit. `CopyClip.exe --status` and the tests find the daemon through it.
- The server queues up to 128 pending connections, because the window fires several requests at once and Windows refuses connections past a small backlog.

## Request checks, in order

1. The `Host` header must be `127.0.0.1:<port>` or `localhost:<port>`, compared lower case. Anything else gets 403 `bad host`. This defeats DNS rebinding.
2. `GET` of a static path is served without auth (table below).
3. Any other path not under `/api/` gets 404.
4. Auth. The `X-CopyClip-Token` header equal to the token (constant time) passes. Otherwise the `cc_token` cookie must equal the token, and for anything other than GET the `Origin` header must be `http://127.0.0.1:<port>` or `http://localhost:<port>` and the content type `application/json`. Failure gets 401 `unauthorised`.
5. Bodies over 256 KiB get 413. An empty body is `{}`. A body that is not JSON gets 400. A body that is not a JSON object gets 400 `the request body must be a JSON object`.

## Response format

- JSON responses use `application/json`. Every response carries `Cache-Control: no-store`, `X-Content-Type-Options: nosniff` and `Content-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' https://api.github.com; frame-ancestors 'none'`.
- Errors are `{"error": "<message>", "problems": [<text>, ...]}` with the HTTP status. Config validation failures are 422 with the problem list.
- Saved pictures (`/api/activity/<id>/image`) are sent as the raw image with `Cache-Control: private, max-age=300`.
- HEAD is answered like GET without a body.

## Static files

| Path | File | Type |
| --- | --- | --- |
| `/` | `ui/index.html` | `text/html; charset=utf-8` |
| `/app.css` | `ui/app.css` | `text/css; charset=utf-8` |
| `/app.js` | `ui/app.js` | `application/javascript; charset=utf-8` |
| `/favicon.ico` | `copyclip.ico` | `image/x-icon` |
| `/icon.png` | `ui/icon.png` | `image/png` |

`/?t=<token>` with the right token sets `cc_token=<token>; HttpOnly; SameSite=Strict; Path=/`. A wrong token gets 403 `bad token`. No other path is ever read from disk.

## Routes

| Method and path | Body or query | Answer |
| --- | --- | --- |
| GET `/api/status` | | Status object, below |
| GET `/api/activity` | `limit` 1 to 500 (default 100), `after` (id), `kind` (`text`, `image`, `camera`, or `sensitive` for sensitive rows), `status`, `q` | `{"events": [...], "total": n}`, newest first |
| GET `/api/activity/<id>/image` | | The saved picture, or 404 |
| POST `/api/activity/<id>/copy` | | Puts the row's text or picture on this PC's clipboard as a local copy. `{"copied": true}` |
| POST `/api/activity/clear` | | `{"ok": true}` |
| GET `/api/logs` | `level` (`ALL`, `DEBUG`, `INFO`, `WARNING`, `ERROR`), `device`, `q`, `limit` 1 to 2000 (default 400) | `{"entries", "matched", "total_lines", "folded_groups", "size"}` |
| POST `/api/logs/clear` | | Rolls the log over. 501 when unavailable |
| GET `/api/config` | | `{"config", "restart_keys", "defaults"}`. A missing or broken file returns defaults |
| PUT `/api/config` | Keys to change. Underscore keys are ignored | `{"saved", "applied", "restart_required"}`, or 422 with problems |
| GET `/api/key` | `reveal=1` adds the key text | `{"exists", "age_days"}` |
| POST `/api/key/rotate` | | Writes a new 64-hex key atomically, sends CONF to connected devices, updates the push listener. `{"rotated": true, "updated_devices": [...]}` |
| POST `/api/pause` | `{"paused": bool, "minutes": optional 0 to 1440}` | `{"paused", "paused_until"}` |
| POST `/api/devices` | `{"device": {...}, "group": name or "none"}` | Adds a device to config. `{"saved": true, "restart_required": ["devices"]}` |
| PUT `/api/devices/<name>` | Same body, partial fields allowed | Same |
| DELETE `/api/devices/<name>` | | Removes it and its group membership |
| POST `/api/devices/test` | `{"address", "transport"}` | Step results for adb connect and get-state, or a TCP port check |
| POST `/api/devices/<name or all>/reconnect` | | Runs `adb connect` in the background. `{"started": [...]}` |
| POST `/api/devices/<name>/pause` and `/resume` | | Persists the list to `<state_dir>/paused_devices.json` |
| POST `/api/devices/<name>/availability` | `{"availability": "always" or "occasional"}` | Saves it in the config as `availability` on the device. Occasional devices are not counted as a problem while offline, and clips for them still wait and send. No restart. `{"name", "availability"}` |
| GET `/api/folders` | | The picture folders worth a button. `{"folders": [{"path", "exists", "open", "sources"}]}`, one entry per distinct place. `open` is the id for `/api/folders/open` and `sources` lists everything that saves there. Camera appears only when its backup is on |
| GET `/api/hotkeys` | | `{"available", "config", "problems", "status", "actions", "defaults", "last"}`. `config` is the canonical setting, `status` has one entry per binding with `state` (`registered`, `conflict`, `failed`, `disabled`, `invalid`) and `detail`, `actions` is the registry with risk classes, `available` is false in headless mode |
| PUT `/api/hotkeys` | Any of `enabled`, `allow_egress`, `bindings` | Merges into the current setting, validates the whole result (422 with `problems`, nothing written), saves it and registers the keys at once. Answers like GET |
| POST `/api/folders/open` | `{"which": "screenshots", "camera", "logs" or "device:<name>"}` | Opens Explorer. `{"opened": path}` |
| POST `/api/send-clipboard` | | Sends this PC's current text to every device. `{"sent": chars}` |
| POST `/api/pick-folder` | `{"initial": path}` | Native folder dialog. `{"path": ""}` when cancelled |
| POST `/api/releases/open` | | Opens the releases page of this repository in the default browser. The address is fixed |
| POST `/api/releases/installer` | `{"tag"}` | Starts the download of that release's installer in the default browser. Only an exact version tag such as `v4.0.0-alpha.4` is accepted, and the address is built from fixed parts. 400 otherwise |
| POST `/api/pick-file` | `{"save": bool, "suggested": name}` | Native dialog for a `.ccbackup` file. `{"path": ""}` when cancelled, 501 in headless mode. Rust only, like the three rows below (ADR 0011) |
| POST `/api/backup/export` | `{"path", "password"?, "include_logs"?, "ui"?}` | Writes the backup. 400 unless the path is absolute and ends in `.ccbackup`, 422 for a short password. `{"saved", "path", "protected", "has_pairing_key", "log_files"}` |
| POST `/api/backup/preview` | `{"path", "password"?}` | Changes nothing. `{"state": "needs_password"}`, `{"state": "wrong_password"}` or `{"state": "ready", "summary"}`. 422 for a damaged file or invalid settings |
| POST `/api/backup/restore` | `{"path", "password"?}` | Keeps a copy of the old settings and key, writes the new ones and restarts. `{"restored", "restarting", "ui", "safety_copy", "pairing_key_restored"}`, 422 with nothing changed on any failure |
| POST `/api/ui/open` | `{"route": screen}` | Opens or focuses the window. 501 in headless mode |
| POST `/api/ping` | | Marks the window as connected for 15 s |
| POST `/api/restart` | | Starts a replacement daemon that takes over, after 0.3 s |
| POST `/api/quit` | | Quits after 0.3 s |

Device names in paths match `[\w-]{1,32}`. Activity ids are 1 to 12 digits. Screens are `overview`, `devices`, `activity`, `logs` and `settings`.

## Status object

```json
{
  "paused": false, "paused_devices": [], "paused_until": null,
  "nodes": {"laptop": {"available": true, "locked": false, "paused": false, "last_error": null, "last_clip_ts": 0.0,
                       "kind": "this-pc", "address": "", "transport": "adb", "label": "This PC", "enabled": true}},
  "uptime_s": 0, "domains": [{"domain": "samsung", "healthy": true, "representative": "phone", "members": {}}],
  "outbox": ["node:pixel"], "outbox_targets": ["pixel"], "stats": {"observed": 0, "delivered": 0, "skipped": 0, "queued": 0},
  "version": "3.0.0", "pid": 0, "ui_connected": false, "nav": {"route": "", "id": 0}, "server_time": 0.0
}
```

## Activity row

`id`, `ts`, `kind` (`text`, `image`, `camera`), `size` (characters for text, bytes otherwise), `origin`, `status` (`delivered`, `queued`, `skipped`, `paused`, `partial`, `insync`), `targets` (`[{"node", "status"}]` with `delivered`, `deferred`, `mirrored`, `queued`, `paused`, `superseded`, `rejected`), `reason`, `latency_ms`, `fingerprint` (empty for sensitive rows), `sensitive`, `preview` (first 140 characters of text, never for sensitive rows or images, absent when previews are off), `has_image`, `has_text`. Full text up to 20,000 characters is kept in memory for Copy and never sent to the window. The log holds 500 rows in memory and nothing on disk.

## Log entry

`ts`, `ts_last`, `level`, `name`, `message`, `detail` (traceback lines), `count` (folded repeats). The parser reads the last 768 KiB of `copyclip.log` with the line pattern `^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}) (\w+)\s+([\w.\-]+): (.*)$` and folds `(previous message repeated N more times)` into the line above.

## Window contract

- The launch URL is `http://127.0.0.1:<port>/?t=<token>#/<route>`. The page removes the token from the address bar after the cookie is set.
- The page polls `/api/status` every 1.5 s while visible and every 5 s while hidden, polls activity and logs every 2 s while visible, and pings every 5 s.
- `nav.id` changes when the daemon asks an open window to switch screen (tray menu Settings or View logs). The page follows it.
- After 25 s without the daemon the page shows an offline state and closes itself. After POST `/api/restart` it closes itself 1.5 s later and the new daemon opens a fresh window.
- Hash routes: `#/overview`, `#/devices`, `#/activity`, `#/logs`, `#/settings`, plus `#/flyout` for the small tray popup.
- Theme (`cc_theme`) and muted notices (`cc_quiet`) live in the page's localStorage. In Tauri that is the WebView2 user data folder under the data directory.
- The Tauri host gives the page no IPC permissions. Everything goes through this API, so the page behaves the same in both hosts.
