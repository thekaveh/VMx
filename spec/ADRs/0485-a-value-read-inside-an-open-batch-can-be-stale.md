# ADR 0485 — A value read inside an open batch or scope can be stale after it

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (decision record; chapter 24 states the rule when the
  flavors land)
- **Clarifies:** [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md).
  Related: #3097, #2132, #2167.

## 1. Context

A settle announces a value only when it differs from the value at the end of the last settle
([proposal](../proposals/2026-11-15-registered-reactive-state.md) R7.2). A view can read a
value between two settles, inside an open batch or change scope. When a later write in the
same batch brings the settled value back, nothing is announced, and the view keeps the value
that it read.

1. A hub batch inside a collection batch. `title` is a computed over `rows.length` and
   `filter`, and `rows` has two items. The hub delivers the announcement of `title` when the
   hub batch closes, after `filter = "x"` and `rows.pop()`. The view reads `1 rows x`. Then
   `rows.push("c")` brings the value back to `2 rows x`, which is the settled value.
1. A direct read. A view reads a computed over a list after `append("a")` in a list batch,
   and `clear()` follows in the same batch.

## 2. Decision

1. R7.2 and R9.4 keep their meaning. A settle compares with the settled value only.
1. A view that reads a value inside an open batch or change scope reads it again after the
   outermost one closes.
1. A hub batch that surrounds a collection batch gives the view the current value. Open the
   hub batch outside the collection batch, not inside it.

## 3. Consequences

- The view of case 1 does nothing wrong, and it can stay stale until the next change.
- One unit test for each case in each flavor pins the behavior. No library code changes, and
  no conformance ID is added.
- In Swift, `ObservableList.withBatch` holds the deliveries until it closes, so a hub batch
  inside it does not show case 1. A container batch does, and the Swift test uses one.

## 4. Rejected alternatives

- **Announce again when an observer read the value during its own announcement.** This fixes
  case 1 and not case 2. In a TypeScript trial, 6 of 30,000 random programs ran without end.
- **Mark the value at every read by an observer.** An observer with a re-entry guard then
  runs without end.
- **Mark the value when the graph delivers its announcement.** A hub in a batch passes the
  message on later, so this misses case 1.
