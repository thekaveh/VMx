# ADR 0509 — `ValueChanged` and `ActiveChanged` deliver nested changes in order

- **Status:** Accepted
- **Date:** 2026-12-27
- **Spec version:** 3.30.0 (chapter 15 §4.3 and §9, chapter 22 §3 and §4; chapter 12 `DPROP-021` and `DISC-011`)
- **Extends:** [ADR-0474](0474-expandable-state-delivers-nested-changes-in-order.md), whose §3 left
  these two streams unchanged. Related: [ADR-0009](0009-cross-flavor-divergence-catalogue.md),
  [ADR-0450](0450-derived-property-values-stream.md),
  [ADR-0473](0473-typescript-hub-finishes-a-delivery-before-disposal-completes.md),
  [ADR-0498](0498-discriminator-modal-emission-and-no-replay.md), #3150, #3262.

## 1. Context

ADR-0474 made `IsExpandedChanged` deliver a nested change after the value in progress. Its
consequences left `ValueChanged` of `DerivedProperty` and `ActiveChanged` of `DiscriminatorVM`
unchanged. In C#, Python and TypeScript both streams still sent a nested change inside the first
delivery, so a later subscriber received the new value first and the old value last. In Swift,
`ActiveChanged` did the same, while the order of `ValueChanged` already held in the test
scenario. In all four flavors a disposal inside a delivery still delivered the waiting change.
Chapter 15 §4.3 already asked for the order of a `ValueChanged` subscriber, so the code did not
meet the chapter.

## 2. Decision

1. A change that a subscriber makes sets `Value` or `ActiveKey` at once. Its notification waits
   until the change in progress has reached every subscriber, so every subscriber receives the
   changes in order and the last one it receives is the current one.
1. Modal calls on a `DiscriminatorVM` follow the same rule, because they change the key through
   the same path.
1. `DPROP-021` and `DISC-011` test the rule in every flavor. Rust changes no library code.
1. C#, Python and Swift guard the waiting changes with a lock, as ADR-0474 §2 decided. TypeScript
   drains its queue on the one thread that delivers.
1. A disposal inside a delivery completes the stream once and drops the changes that wait. C#,
   Python, TypeScript and Swift do so. Rust keeps the order of its streams (ADR-0474 §2). A waiting
   key of `ActiveChanged` reaches the later subscribers before the completion. A waiting change of
   a `DerivedProperty` sits in its source stream, so the disposed property drops it.

## 3. Consequences

- A nested `SetActiveKey` or source emission returns before its notification. `Value` and
  `ActiveKey` are current when it returns.
- In C#, Python and Swift, a key or value change that another thread makes during a delivery waits
  in the same way, and the thread that delivers sends it (ADR-0474 §3).
- The `Values` stream of `DerivedProperty` keeps its order, and Rust keeps its streams as they are.

## 4. Rejected alternatives

- **Deliver a nested change at once and tell subscribers to read the current value.** Every
  subscriber would need the warning. ADR-0474 §4 rejected the same for `ExpandableState`.
- **Drop a nested change in Rust too.** Rust's queue already delivers a waiting key in order, so
  a change to Rust would alter working behavior and fix no defect.
