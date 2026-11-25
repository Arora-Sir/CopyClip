# ADR 0001: Parallel rewrite with Python as the oracle

- Status: accepted
- Date: 2026-11-19, confirmed 2026-11-25

## Context

The Windows hub is about 9,100 lines of Python that work every day. The owner wants a single native exe with lower memory, faster start-up and in-process supervision. A rewrite in place would leave sync broken for as long as it takes, and the existing behaviour is encoded in dozens of measured workarounds (QUIRKS.md).

## Decision

Rewrite the hub in Rust on branch `feat/rust-hub` while Python stays in production on main. Python is the oracle: shared vectors are generated from it, the black-box tier runs against both, and Rust ships only when every parity row passes. A behaviour fix lands in Python first, then in Rust, so the oracle stays correct.

## Consequences

- Sync never depends on unfinished code.
- Every bug fix during the port is done twice. The vectors and the black-box tier keep the two from drifting.
- Cutover is one switch with a rollback path, not a gradual mix of languages.

## Alternatives considered

- Rewrite module by module behind a Python shell (PyO3). Rejected because the hub's threads, the clipboard window and the HTTP server cross module lines, so half-ported states would be the riskiest code in the project.
- Stay on Python. Rejected by the owner. The measured gains are still to be confirmed in BASELINE.md.
