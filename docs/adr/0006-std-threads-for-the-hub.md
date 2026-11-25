# ADR 0006: std threads for the hub

- Status: accepted
- Date: 2026-11-25

## Context

The Python hub is a handful of long-lived threads that block on pipes, sockets and the clipboard message loop: one supervisor per device, one reader per channel, a tick thread, the push listener and the HTTP server. The number of devices is small (three today).

## Decision

The Rust hub mirrors that design with `std::thread` and channels. No async runtime in hub code. Tauri brings its own runtime for the window side, and the hub never uses it.

## Consequences

- Each Python thread maps to one Rust thread, which keeps the port reviewable line by line against the oracle.
- Blocking calls (adb pipes, `OpenClipboard` retries, ACK waits) stay simple.
- About a dozen threads at 64 KiB to 1 MiB of reserved stack each is fine at this scale. A design for hundreds of devices would revisit this.
