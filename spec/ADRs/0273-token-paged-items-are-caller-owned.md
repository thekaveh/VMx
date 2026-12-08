# ADR 0273 — A token pager never disposes the items it holds or drops

- **Status:** Accepted (extended by ADR-0301)
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 21 §6.2 and §8; chapter 12 `COL-077`)
- **Extends:** [ADR-0069](0069-token-paged-composition.md). Related: ADR-0099, ADR-0261, #2282, #1627.

## 1. Context

`TokenPagedComposition.dispose()` releases its commands and streams. It does not dispose
the item view-models that it holds. No spec text or ADR said who owns those items, so a
consumer patched `dispose` to release them. All five flavors already leave item
ownership with the caller, and ADR-0261 has the composition destruct only the items that
its own failed operation constructed.

## 2. Decision

The caller owns every item that the fetch function returns. `TokenPagedComposition`
never disposes an item, and it destructs an item only in the ADR-0261 rollback of an
item that its own failed operation constructed. A replacing refresh, a fetched page that
is not committed, and `dispose()` (first or repeated) leave every item in the status it has.

## 3. Consequences

- No behavior change. The rule is what all five flavors already do.
- Consumers that dispose items after `dispose()` keep doing so. #1627 may add an opt-in
  release callback on top of this rule.

## 4. Rejected options

- The pager disposes its held items at `dispose()`. An owning pager would dispose items
  that a caller still shows or shares, which breaks every current consumer.
- The pager disposes an item it drops from the accumulator. A dropped item may still be
  in use elsewhere, so the pager cannot know that the item is free.
