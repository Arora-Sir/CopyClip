# ADR 0010: Choices that change what CopyClip does live in config.json, not in the browser

- Status: accepted
- Date: 2026-12-06

## Context

The Occasional mark for a device was stored in the browser's localStorage. The Python hub's Chromium window and the Rust hub's WebView2 window each had their own list, and a cleared profile or a reinstall lost it. The mark also changes what CopyClip reports, so it is a setting and not a view preference. The button text named the action, which read like the opposite of the state.

## Decision

- A choice that changes behaviour or what is reported is stored on the hub in `config.json` and exposed in `/api/status`. Availability is `availability` on each device, `always` or `occasional`, set with `POST /api/devices/<name>/availability`, validated in core and never a restart.
- Choices that only change how a screen looks may stay in the browser, for example the theme.
- The window shows the state as words, Always online or Occasional, with a line that says what it does, and never a verb button that has to be decoded.
- Marks saved by older versions are moved to the hub once on the first status load, then removed from the browser.
- The key is Rust only. The Python hub ignores it, so rollback works.

## Consequences

The mark survives a new profile, a reinstall and a switch between hubs, and it can be backed up with the config. The status payload gains one field per device.
