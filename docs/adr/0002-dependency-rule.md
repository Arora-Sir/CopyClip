# ADR 0002: Dependency rule

- Status: accepted
- Date: 2026-11-19

## Context

The Python code uses the standard library only, which kept it immune to broken packages. A Rust hub without crates would mean hand-writing an HTTP server, SHA-256, JSON and the Win32 bindings.

## Decision

Main keeps zero runtime dependencies until cutover. The Rust code may use crates that meet all of these:

- actively maintained, with a release in the last 18 months or an obviously finished scope
- a licence compatible with Apache-2.0 (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode)
- listed in NOTICE when it ships in the exe
- `cargo deny check` passes (licences, advisories, duplicate versions reviewed)
- needed for something that would otherwise be a significant amount of security-sensitive or platform code

The Java helper and the Python dev tools stay dependency-free.

## Consequences

`Cargo.lock` is committed. Adding a crate needs a line in the PR explaining which criterion it meets. The initial set is in `rust/README.md`.
