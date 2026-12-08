# ADR 0271 — PagedComposition publishes its paging properties in a stated order

- **Status:** Accepted
- **Date:** 2026-12-05
- **Spec version:** 3.30.0 (chapter 21 §5.1, §5.5, §5.7, §7.2 and §8; chapter 12 `COL-076`)
- **Related:** [ADR-0208](0208-rust-collection-local-events-and-paging-notifications.md), [ADR-0251](0251-paged-composition-moves-clamp-a-stale-index.md), #1782.

## 1. Context

All five flavors send the same `PagedComposition` property-change sequences, but chapter
21 §5 stated none of them. The §5.1 shape had no property-changed member, and §5.5 said
that Rust uses "the Swift order", which no chapter defined. ADR-0251 left open whether a
clamping page move publishes `PageCount`.

## 2. Decision

Chapter 21 §5.7 gives a notification table for each trigger, in order, in the flavor
idiom. A clamping page move publishes no `PageCount` (ADR-0251), and no flavor publishes
a `Count` notification. The §5.1 shape gains the property-changed member. `COL-076` checks
each sequence in order in all five flavors, and ADR-0009 §2.25 lists the Swift member.

## 3. Consequences

- No behavior change. The flavors already send these sequences.
- Four flavors gain an ordered test, and the Python and Rust tests are now normative.

## 4. Rejected alternatives

- Adding `PageCount` to a clamping move, or a `Count` notification. Behavior would change
  for no consumer.
- Extending `COL-031`. It covers composite source observation only.
