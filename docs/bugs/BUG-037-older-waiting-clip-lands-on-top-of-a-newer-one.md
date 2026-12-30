# BUG-037: An older waiting clip could land on top of a newer one

**Status:** CLOSED on tests on 2026-12-30, released in 4.0.1. Long everyday use not observed.

## What happened

A clip that could not be written yet waits in the outbox. A newer clip that was then written did not remove it, so the older clip was written over the newer one at the next retry. A new copy made on the device itself did not remove it either.

## Measured

| Check | Result before the fix |
| :--- | :--- |
| Unit test, write fails for the first clip and succeeds for the second | The device received `older`, `newer`, `older` |
| Unit test, a new copy is made on the device while a clip waits for it | The device received the waiting clip after its own copy |
| Sandbox with the released 4.0.0, clipboard held for 50 seconds | The newest clip never stayed on the clipboard |

In the same Sandbox test on 4.0.1 the newest clip reached the clipboard after 0.5 seconds and was still there 5 seconds later.

## Cause

`Hub::deliver_to_node` and `Hub::deliver_to_domain` in `rust/crates/copyclip-core/src/hub.rs` queued a clip on failure and removed it only when the queue itself delivered it.

## Fix

`Hub::on_clip` empties the outbox when a new copy arrives, before routing it. Routing queues the new clip again for any target that cannot take it. A copy that the sharing rules reject still removes what waits for its own device and domain. A late report of an old clip is not a new copy, so it removes nothing.

A device that reconnects and reports a clip the hub has never seen counts as a new copy. The order against a waiting clip cannot be known, and keeping the reported clip leaves every device with the same content.

## Test

Four tests in `rust/crates/copyclip-core/src/hub/tests.rs`: a newer delivery, a newer delivery to a domain, a copy made on the device, and a late report of an old clip.

## Not observed

Long everyday use on this PC and the phone. Reopen this if an old clip ever replaces a newer one.
