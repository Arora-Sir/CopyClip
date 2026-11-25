# ADR 0003: ClipBridge stays Java and the wire stays frozen

- Status: accepted
- Date: 2026-11-18, amended 2026-11-25

## Context

ClipBridge runs on each device as a dex under the shell UID through `app_process`. Android grants background clipboard access to that identity and to almost nothing else. Its device quirks (BUG-009, 010, 012, 014, 015) are solved in Java and verified on three phones.

## Decision

The helper stays Java and the protocol in PROTOCOL.md is frozen. The Rust hub speaks exactly the same lines. The one deliberate change during the port is the BUG-026 handshake order, which landed in Python, Java and Kotlin before any Rust code.

## Consequences

The hub ships the dex next to the exe and pushes it on connect as today. Any later protocol change needs a version handshake first, because today an old and a new side simply fail closed.
