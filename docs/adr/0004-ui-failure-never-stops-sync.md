# ADR 0004: A window failure never stops sync

- Status: accepted
- Date: 2026-11-25

## Context

BUG-018: the Tk dashboard ran inside the tray process, a Tcl panic killed the process, and sync stopped with it. The window must be at least as isolated after the port.

## Decision

- The web content renders out of process (WebView2 renderer and GPU processes).
- Hub, nodes, push listener and API run on their own threads. The main thread only runs the tray and window event loop and never waits on hub work.
- Hub code never calls into the window. The window talks to the hub only through the loopback API, like any browser tab.
- A supervisor process restarts the worker if it dies (500 ms backoff, stops after 5 crashes in 60 s) and logs to `logs/supervisor.log`.

## Consequences

A crash in the WebView2 renderer loses the window, not sync. A crash in the worker process (including a panic in the window host) is restarted within about a second. Sync on the devices does not depend on the window being open at all.
