# CopyClip in Rust: the spec pack

> Status, 2026-12-08: the Python hub is removed from `main` (tag `archive/python-hub-final`). The files in this folder that compare the two builds are a record of the port. PROTOCOL.md, CONTROL-API.md, RUNTIME.md and QUIRKS.md remain the behaviour contract, and Python file names in them refer to the tag.

Status on 2026-12-09: the Rust app is the only Windows app on `main` and the latest release is 4.0.0-alpha.3 (a pre-release, 3.0.0 is still Latest). Open before a full release: Narrator, high contrast and display scaling checks, a long soak, an idle-PC baseline, and the signing decision.

## Reading order

1. [PROTOCOL.md](PROTOCOL.md) for every byte on the wire.
2. [QUIRKS.md](QUIRKS.md) for every workaround a port must keep, and the ones that go away.
3. [RUNTIME.md](RUNTIME.md) for processes, start-up, config, files and threads.
4. [CONTROL-API.md](CONTROL-API.md) for the HTTP API the window uses.
5. [PARITY-TESTS.md](PARITY-TESTS.md) for how Rust is judged against Python.
6. [BASELINE.md](BASELINE.md) for the numbers Rust must meet.
7. [CUTOVER.md](CUTOVER.md) for the switch and the rollback.

## Decisions

| Decision | Record |
| --- | --- |
| Parallel rewrite with Python as the oracle, behaviour fixes in Python first | [ADR 0001](../adr/0001-parallel-rewrite-python-oracle.md) |
| Dependencies allowed for Rust, with criteria | [ADR 0002](../adr/0002-dependency-rule.md) |
| ClipBridge stays Java, the wire is frozen | [ADR 0003](../adr/0003-java-helper-and-frozen-wire.md) |
| A window failure never stops sync | [ADR 0004](../adr/0004-ui-failure-never-stops-sync.md) |
| Tauri 2 window hosting the existing HTML UI | [ADR 0005](../adr/0005-tauri-shell-for-the-html-ui.md) |
| std threads for the hub | [ADR 0006](../adr/0006-std-threads-for-the-hub.md) |
| Tag, keep a rollback window, then remove Python | [ADR 0007](../adr/0007-python-removal.md) |
| Per-user installer, signed updater, data folder | [ADR 0008](../adr/0008-distribution.md) |

## Open decisions

- Code signing for the installer (SmartScreen). Costs money, the owner decides.
- Soak length and rollback window length.
- Minimum supported Rust version. `rust/Cargo.toml` sets 1.85.

## Go or no-go

Spikes B1 (clipboard), B2 (Tauri shell) and B3 (PNG) pass, the baseline is measured, and the owner says yes. The plan of record is kept outside the repo by the maintainer. This folder holds everything a contributor needs.
