# ADR 0503 — Chapter 21 lists the local channels of `ObservableDictionary` per flavor

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 21 §2.5, §4.1, §4.2 and §4.6; `COL-022`)
- **Related:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md) §2.53,
  [ADR-0208](0208-rust-collection-local-events-and-paging-notifications.md),
  [ADR-0292](0292-empty-clear-publishes-nothing.md), #1780.

## 1. Context

The shape of chapter 21 §4.1 gave the dictionary one local channel, `CollectionChanged`. Only C#
has it. Python, TypeScript and Swift have four granular streams that §4 did not list, C# has the
same four as events, and Rust has `collection_changed()`. Three rules ordered the hub message
after `CollectionChanged`, a channel that three flavors do not have.

## 2. Decision

1. §4.1 lists the channels, and a table maps each mutation to its event, its payload and the Rust
   action.
1. The hub message follows the last local event that each flavor has. §4.2, §4.6 and `COL-022`
   say so.
1. The rule in §2.5 about a later `CollectionChanged` event names the C# dictionary.
1. ADR-0009 §2.53 records the channel sets.

## 3. Consequences

No behavior, public API or conformance ID changes.

## 4. Rejected alternatives

- **Add `CollectionChanged` to Python, TypeScript and Swift.** That is new public API, and no
  consumer asked for it.
