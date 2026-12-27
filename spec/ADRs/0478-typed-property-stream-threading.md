# ADR 0478 — A typed property stream is ordered and converges across threads

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 05 §2.4)
- **Extends:** [ADR-0335](0335-component-vm-value-stream.md). Related:
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md) (§2.45),
  [ADR-0450](0450-derived-property-values-stream.md), #2176, #3025.

## 1. Context

The typed property stream of [chapter 05 §2.4](../05-component-vm.md) had no rule for a
property that changes on more than one thread, and the four threaded flavors differed.
Python dropped a change made during the first read. Python, Swift and Rust read the property
with no lock and stored the value later, so they could deliver an older value after a newer
one. The subscriber then held a wrong value until the next change. C# called the getter and
the subscriber under the subscription lock, so a subscriber that waited for a thread which
changed the property blocked forever.

## 2. Decision

Chapter 05 §2.4 gets rule 8. A subscription delivers one value at a time and no older value
after a newer one. When no notification is in progress, its last value equals the property.
It can skip a value that a newer one replaced. The helper holds no lock while it calls the
getter or the subscriber.

Each threaded flavor uses the same algorithm:

1. A read is accepted only if no other read was accepted since it began. Else the property
   is read again. So each accepted read began after the one before it ended, and the accepted
   values are in the order in which the property had them. No read waits for another one.
1. An accepted value that differs from the baseline goes into a queue. One thread at a time
   delivers the queue, with no lock held.
1. The first read runs with no lock. A notification that arrives before it ends is
   remembered, and the property is read again after the baseline was delivered.
1. An error and a completion are delivered after the queued values. A completion also waits
   for the reads in progress, except for the first one.

## 3. Consequences

- A change that a subscriber makes while it handles a value is delivered after that call
  returns, and not inside it. TypeScript runs on one thread and does not change.
- A value can be delivered on the thread of another notification, and `Dispose` of a C#
  subscription no longer waits for a delivery that runs.
- A subscription that a disposal of the source overtakes during its first read receives
  completion only.
- The equality can run under the subscription lock, as it does in Rust. It must not block.
- The rule has unit tests in the four flavors and no conformance ID, because TypeScript cannot
  test it.

## 4. Rejected alternatives

- **Support one thread at a time only.** The stream starts with the current value so that a
  consumer can mirror the property, and the mirror could stay wrong.
- **Number each read when it begins and drop a read with an older number.** Two reads can
  overlap, and the later number can then hold the older value. A test with three threads
  delivered 0, 2, 1.
- **Hold one lock during the read and the delivery.** The order is right, but a subscriber
  that waits for another thread can deadlock.
