# ADR 0307 — `FilteredCompositeVM` gains a public `Refresh()`

- **Status:** Accepted
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 06 §9; chapter 12 `COMP-061`)
- **Extends:** [ADR-0070](0070-filtered-and-scored-composite-views.md). Related:
  [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0207](0207-rust-filtered-views-and-heterogeneous-tree-walks.md),
  [ADR-0305](0305-filtered-view-paging-source.md), #1631.

## 1. Context

`FilteredCompositeVM<VM>` (chapter 06 §9, ADR-0070) recomputes its projection
on a source membership change, a predicate change, and a comparer change
(ADR-0306). Chapter 06 §9 also names "a refresh" as a trigger of `Changed`, but
its surface block lists no refresh member.

A predicate often reads state outside the source composite, such as a search
term or a flag. When that state changes, nothing recomputes the view, so its
projection goes stale. Four flavors keep the recompute non-public: C# protected
`Recompute()`, Python `_recompute`, TypeScript protected `_recompute()`, and
Swift internal `recompute()`. Their callers force a recompute by setting an
identical predicate again. Rust already has a public `refresh()` (ADR-0207
§2.1), and ADR-0009 records no divergence for it, so the gap is unrecorded.

## 2. Decision

`FilteredCompositeVM<VM>` gains a public `Refresh()` in every flavor. It runs
the current predicate again over the current source children, reconciles
`Current` by the cursor policy, and fires `Changed` once. The rules are the same
in all five flavors:

1. **Recompute.** `Refresh()` runs the projection recompute that a predicate
   change runs. It installs the new `Visible`, reconciles `Current`, publishes
   one collection `Reset` (ADR-0305), and fires one `Changed`.
1. **Scored view.** `RefreshScores()` and `Refresh()` run the same recompute.
   `RefreshScores()` keeps its behavior.
1. **Failure.** In C#, Python and TypeScript, a predicate that throws during
   `Refresh()` leaves `Visible`, `Current` and `Changed` unchanged, and the error
   propagates, as `SetPredicate` does. Swift and Rust predicates cannot fail.
1. **Dispose.** After `Dispose()`, `Refresh()` changes nothing and fires nothing.

The members are:

| Flavor     | Member                              |
| ---------- | ----------------------------------- |
| C#         | `public void Refresh()`             |
| Python     | `def refresh(self) -> None`         |
| TypeScript | `refresh(): void`                   |
| Swift      | `public func refresh()`, not `open` |
| Rust       | `pub fn refresh(&self)`, unchanged  |

Swift makes the member `public`, not `open`. No subclass needs to override it,
and `open` would let another module change the recompute contract.

## 3. Why

- **The spec already names it.** Chapter 06 §9 lists a refresh as a trigger of
  `Changed`, so a member makes the surface match the text.
- **The member calls the existing recompute.** Each flavor's `Refresh()` runs the
  recompute that `SetPredicate` already runs. It adds no projection logic, and a
  caller no longer depends on a side effect of `SetPredicate`.
- **The view cannot see predicate inputs.** A predicate can read any state, so the
  view cannot observe what changed. The caller says when to recompute, and a
  method is the smallest way to say it.
- **One name for the five flavors.** Rust already has `refresh`. The other
  flavors use their own casing (ADR-0006).

## 4. Rejected alternatives

- **Re-set the predicate.** This is the workaround in use today. It relies on a
  side effect of `SetPredicate`, and a fresh closure is a new predicate that the
  view cannot compare.
- **A force flag on `SetPredicate`.** It adds an argument to a setter that
  Refresh does not need.
- **Making the internal recompute public under its internal name.** The spec
  names the member a refresh, and Rust already uses `refresh`.
- **Observing the state a predicate reads.** A predicate may read anything, so
  the view has no list of signals to subscribe to.

## 5. Consequences

- Each flavor's view gains one public member. `SetPredicate`, `SetComparer`,
  `RefreshScores()` and their rules are unchanged, and `COMP-028` to `COMP-037`,
  `COMP-059` and `COMP-060` pass unchanged.
- `Refresh()` publishes the collection `Reset` that ADR-0305 attaches to each
  recompute, so a pager over the view re-reads `Visible`.
- C# keeps `Recompute()` protected. The public `Refresh()` calls it.
- ADR-0009 needs no entry: after this ADR, `refresh` is part of the shared
  surface, and no flavor differs.
- The new ID `COMP-061` needs a test in each catalog-complete flavor before the
  spec-discipline check passes.
- Out of scope: first, last and wrap cursor moves (#620), the filtered-view
  reference docs (#1681), and the cursor-policy semantics (#1764).

## 6. Relations

- **ADR-0070.** This ADR extends it. The predicate, the cursor policies and the
  `Changed` triggers are unchanged, and `RefreshScores()` keeps its meaning.
- **ADR-0207 §2.1.** Rust's `refresh` is the member that this ADR gives the other
  flavors.
- **ADR-0305.** Each recompute, `Refresh()` included, publishes the `Reset` that
  ADR-0305 defines.
- **ADR-0006.** Each flavor's name is its own idiom.
