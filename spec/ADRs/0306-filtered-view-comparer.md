# ADR 0306 — `FilteredCompositeVM` takes an optional comparer with stable ties

- **Status:** Accepted (Decision rule 6 amended by ADR-0477)
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 06 §9; chapter 12 `COMP-059` and `COMP-060`)
- **Extends:** [ADR-0070](0070-filtered-and-scored-composite-views.md) and
  [ADR-0305](0305-filtered-view-paging-source.md). Related:
  [ADR-0006](0006-idiomatic-api-per-language.md), #1629.

## 1. Context

`FilteredCompositeVM<VM>` (chapter 06 §9, ADR-0070) is a filtered projection
over a source `CompositeVM`. Its shape has no ordering member. Its only order is
the scored view's descending score, with source-order ties
(`ScoredFilteredCompositeVM`). Applications sort the visible items by hand,
after the view and before the pager, and they sort again after every refilter.
The #1629 issue records three hand-written sorts in aws-tui.

ADR-0305 fixes the stage order as filter, then sort, then page, and it leaves
the sort to the view as a separate sub-issue (#2564). Each flavor's view already
computes its projection in one overridable method: C# `OrderedVisible`, Python
`_ordered_visible`, TypeScript `orderedVisible`, Swift `orderedVisible()`, and
Rust `visible()`. A comparer is one step in that method.

## 2. Decision

Decided in the readiness revision of 2026-12-03. The owner confirms or changes
it when reviewing this ADR in the pull request.

The filtered view takes an optional comparer, at construction and through a
setter. The rules are the same in all five flavors:

1. **Order.** The comparer orders the items that pass the predicate. Items that
   compare equal keep source order.
1. **Scored order.** On a scored view, the order is descending score, then the
   comparer, then source order.
1. **Default.** With no comparer, whether it was never set or was cleared, the
   order is unchanged from today.
1. **Recompute.** Setting or clearing the comparer is a projection recompute. It
   installs the new `Visible`, reconciles `Current` (ordering hides no item, so
   `Current` stays), publishes one collection `Reset` (ADR-0305), and fires one
   `Changed`.
1. **Dispose.** After `Dispose()`, the setter changes nothing.
1. **Failure.** In C#, Python and TypeScript, a comparer that throws in the
   setter leaves the previous comparer, `Visible` and `Current` in place, and the
   error propagates, as `SetPredicate` does. During a source change, a throwing
   comparer behaves as a throwing predicate does.

The members are:

| Flavor     | Construction                                                                              | Setter                                                                        |
| ---------- | ----------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------- |
| C#         | the public constructor gains `IComparer<VM>? comparer = null` as its last parameter       | `SetComparer(IComparer<VM>?)`; protected `Comparer` read                      |
| Python     | keyword-only `key` and `reverse: bool = False`                                            | `set_key(key, *, reverse=False)`                                              |
| TypeScript | option `comparer?: (a: VM, b: VM) => number`                                              | `setComparer(comparer \| null)`                                               |
| Swift      | `convenience init(_:cursorPolicy:predicate:areInIncreasingOrder:)`                        | `setOrder(_:)`, taking `((Child, Child) -> Bool)?`                            |
| Rust       | none: the view has no subscriber before `new` returns, so the comparer is set after `new` | `set_order(compare)` takes a closure that returns `Ordering`; `clear_order()` |

## 3. Why

- **One step in an existing method.** Every view already builds `Visible` in one
  overridable method, so the comparer adds one step to it and no stage type.
- **Stable ties keep rows still.** A refilter re-sorts the visible set. With
  source-order ties, equal items do not move on screen.
- **Each flavor keeps its comparer idiom.** ADR-0006 asks for the native shape:
  `IComparer<VM>`, `key` with `reverse`, a compare function,
  `areInIncreasingOrder`, and a closure that returns `Ordering`.

## 4. Rejected alternatives

- **A separate sort stage type.** It would be a second projection with its own
  `Current`, so two cursors would need reconciling.
- **Rewriting the scored view as a comparer.** Null scores filter items out,
  which is not an ordering, and `COMP-036` and `COMP-037` would change.
- **An unstable sort.** A refilter would reorder equal items and move rows on
  screen.
- **One key-selector shape for every flavor.** ADR-0006 prefers the idioms, and
  a single shape would fight each of them.

## 5. Consequences

- Every flavor's view gains an optional comparer. A view without one orders as
  before, and `COMP-028` to `COMP-037` and the #1629 IDs pass unchanged.
- Setting or clearing the comparer publishes one `Reset`, so a pager over the
  view re-reads `Visible` (ADR-0305). The pager needs no change, because the
  sort runs inside the view.
- The new IDs `COMP-059` and `COMP-060` need a conformance stub in each
  catalog-complete flavor before the spec-discipline check passes. The stubs
  land with the flavor implementation in the same pull request.
- Out of scope: a comparer argument on the scored constructors (the setter
  covers scored views), multi-key helpers (a comparer composes keys),
  `SearchableState` ordering (ADR-0305 rejects it), and cursor moves (#620).

## 6. Relations

- **ADR-0070.** This ADR extends it. The predicate, the cursor policies and the
  `Changed` triggers are unchanged. The scored view's order gains a middle key.
- **ADR-0305.** This ADR extends it. It uses that ADR's `Reset` and its stage
  order of filter, then sort, then page.
- **ADR-0006.** Each flavor's comparer type is that flavor's idiom.
- **#1629 and #1630.** #1630 can use the comparer for the flagship lists.
