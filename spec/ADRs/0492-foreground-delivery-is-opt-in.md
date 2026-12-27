# ADR 0492 — VMx publishes notifications on the changing thread and marshals only listed deliveries

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 11 §3 and §3.1; the titles of `THR-001` and `THR-003`)
- **Clarifies:** [ADR-0047](0047-v3-lifecycle-threading-semantics.md) §2.2. Related:
  [ADR-0061](0061-swift-hierarchical-threading-divergences.md) §2.8,
  [ADR-0195](0195-command-continuation-timing-order-and-thread.md),
  [ADR-0218](0218-container-rollback-errors-walk-resumption-and-single-start.md), #1765.

## 1. Context

Chapter 11 §3 said that VMs MUST dispatch property, `CollectionChanged` and `IsCurrent`
notifications through `IDispatcher.Foreground`. It then allowed an implementation to leave the
thread to the subscriber. Every flavor does the second: it sends these notifications on the
calling thread. So the first rule named a guarantee that no flavor gives.

The flavors do marshal four things to the foreground:

- the terminal status of a background construct or destruct, and its rollback;
- a selection call with `AsyncSelection(true)`;
- the rest of a walk that waited for a child;
- in Swift only, the `IsCurrent` notification of the previous current child (ADR-0061 §2.8).

Chapter 11 §3.1 cited a duty in §3 to mutate a composite on the foreground. §3 did not state it.

## 2. Decision

1. Chapter 11 §3 starts with the rule that the flavors meet, and lists the four deliveries.
1. It names how a subscriber opts in to foreground delivery, on the hub and for the local
   `CollectionChanged` event.
1. A consumer mutates a composite or a group on the foreground. VMx does not check this.
1. The titles of `THR-001` and `THR-003` name the `ObserveOn` subscriber that both tests use.
1. The Swift `IsCurrent` delivery stays. It is a recorded divergence, and chapter 11 §3 lists it.

## 3. Consequences

No behavior, public API or conformance ID changes.

## 4. Rejected alternatives

- **Remove the Swift foreground delivery.** That changes the behavior of one flavor, and no
  consumer reported a problem.
- **Keep both options in §3.** They say how a flavor can comply, not what a subscriber receives.
