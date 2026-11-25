# ADR 0007: Tag, keep a rollback window, then remove Python

- Status: accepted
- Date: 2026-11-25

## Decision

At cutover the last Python commit is tagged `archive/python-hub`. Python stays in the tree for a rollback window the owner sets, and can be started on the same config and state at any time (CUTOVER.md). After the window, one commit removes the Python hub, its internal tests and its launch scripts. The vectors, the black-box harness and the Python dev tools stay.

## Consequences

Two implementations live side by side for a while, and fixes during that time go to both. History keeps the Python hub for reference through the tag.
