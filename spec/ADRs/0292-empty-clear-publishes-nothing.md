# ADR 0292 — An empty Clear changes nothing and publishes nothing

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapters 01 §1.4, 06 §4, 07 §5, 21 §4.2; chapter 12 `COL-022`, `COMP-042`, `COMP-043`, `GRP-012`, `GRP-013`)
- **Related:** [ADR-0037](0037-v2.5-maintenance-clarifications.md), [ADR-0096](0096-serviced-collection-parity.md), [ADR-0142](0142-vm-collections-publish-collection-changes-on-the-hub.md), #1781.

## 1. Context

Chapter 21 makes an empty clear a true no-op for serviced, keyed and `ObservableList` collections, but
says nothing for `ObservableDictionary`, `CompositeVM` and `GroupVM`. An empty clear of those three sent
a local `Reset` and a hub `Reset` in C#, Python, TypeScript and Swift, and it dirtied a batch. The Rust
two-key dictionary did the same. Rust's containers and single-key dictionary already published nothing
for an empty clear.

## 2. Decision

`Clear()` on an empty `ObservableDictionary`, `CompositeVM` or `GroupVM` changes nothing and sends
nothing: no key-view notification, no local event, and no hub message. It is not a mutation, so inside
a batch it does not make the batch publish its `Reset`. Admission and disposal checks still run first, so
an empty clear of a disposed container still fails as before. A non-empty clear is unchanged.

**Why:** one rule covers every collection type. Chapter 21 already makes an empty clear a no-op for serviced,
keyed and list collections, ADR-0037 says that clearing an empty list changes nothing and
emits nothing, and ADR-0096 removed a serviced empty-clear `Reset` as a correction. Chapter 07 §5 already
treats a same-index move as not a mutation, and chapter 01 §1.4 says a mutation that raises no local event
publishes nothing. A `Reset` tells a bound list control to rebuild its view, so an empty clear that sends
one rebuilds the view for no change.

## 3. Consequences

- An application that used an empty-clear `Reset` as a refresh signal stops receiving it. Such an
  application should refresh on the change it made, not on an empty clear.
- C#, Python, TypeScript and Swift change the empty-clear path of three types each; Rust changes only its
  two-key dictionary. Non-empty clears, and every other mutation, are unchanged.
- The conformance IDs `COL-022`, `COMP-042`, `COMP-043`, `GRP-012` and `GRP-013` gain an empty-clear clause
  each. No new ID is added.

## 4. Rejected alternatives

- An empty-clear `Reset` in every flavor. It would change Rust's containers and single-key dictionary, and
  it contradicts the chapter 21 rule for the other collections.
- No rule. The flavors would stay different, and "effective" would stay undefined.
- A new conformance ID. The existing IDs already cover clear publication.
