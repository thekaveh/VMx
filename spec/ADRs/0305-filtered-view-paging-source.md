# ADR 0305 — `FilteredCompositeVM` is an observed paging source

- **Status:** Accepted (extended by ADR-0306)
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 06 §9, chapter 21 §5.5 and §8; chapter 12 `COL-084` and `COL-085`)
- **Extends:** [ADR-0070](0070-filtered-and-scored-composite-views.md) and
  [ADR-0023](0023-paging-capability-and-paged-composition.md). Related:
  [ADR-0014](0014-search-and-filter.md),
  [ADR-0201](0201-notes-showcase-interaction-and-theme-policies.md), #1629, the
  ordering sub-issue, #1630 and #1631.

## 1. Context

`FilteredCompositeVM<VM>` (chapter 06 §9, ADR-0070) is a filtered projection
over a source `CompositeVM`. It offers `Visible`, its own `Current` and
`Changed`. `PagedComposition<TVM>` (chapter 21 §5, ADR-0023) pages a source and
observes that source's change stream (chapter 21 §5.5). No pager can follow a
filtered view.

The view offers only `Visible` and `Changed`, and `Changed` also fires when
`Current` moves. A pager that followed `Changed` would re-publish `Items` on
every cursor move. Chapter 21 §7.1 prescribes filter-then-page, but no pager can
follow the filtered view's projection.

Applications therefore copy the view into a pager by hand. The Rust TUI
companion does this at 11 call sites, and the `COL-021` tests keep a
subscription and a snapshot. Each application keeps its own copy step and its
own page index.

The C#, Python and TypeScript pagers already duck-type a source with a `Reset`
stream: C# `INotifyCollectionChanged`, Python `on_collection_changed` and
TypeScript `collectionChanged`. The view can publish that same shape. Swift and
Rust pagers follow only a `CompositeVM`, so they gain one constructor each.

The decision was taken in the readiness revision of #1629 on 2026-12-03. The
owner confirms it when reviewing this ADR in the pull request.

## 2. Decision

A `FilteredCompositeVM` becomes an observed paging source in all five flavors.
The stage order is fixed as filter, then sort, then page. Ordering is a comparer
on the view, in its own sub-issue; this ADR adds none. `SearchableState` plain
items get no ordering contract, and a C# bindable page collection is not part
of the chain (#1630).

The rules are the same in all five flavors:

1. **Enumeration.** The view enumerates as its `Visible` sequence where the
   flavor enumerates: C#, Python and TypeScript.
1. **Reset.** After each projection recompute, the view runs these steps in
   order: install `Visible`, reconcile `Current`, publish one collection `Reset`,
   then fire `Changed`. A recompute is a source mutation, a predicate change, or
   a refresh (`RefreshScores`, or Rust `refresh`, and the public refresh of
   #1631). A change of `Current` alone publishes no `Reset`. The `Reset` follows
   the failure rule of `Changed`.
1. **Dispose.** `Dispose()` completes the `Reset` stream where `Changed`
   completes. Later calls publish nothing.
1. **Paging.** A pager over the view pages `Visible` in view order. On each
   `Reset` it clamps `CurrentPageIndex` and publishes as for any source change.
1. **Current.** The pager never reads or changes the `Current` of the view or of
   the source composite.
1. **After dispose.** After the view is disposed, the pager keeps paging the
   view's last `Visible`.
1. **Stage order.** The stage order is filter, then sort (the view's ordering),
   then page.

The members are:

| Flavor     | Filtered view                                                                                                                                      | Pager                                                                                                |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| C#         | the class gains `IReadOnlyCollection<VM>` and `INotifyCollectionChanged`: a public `GetEnumerator()`, an explicit `Count`, and `CollectionChanged` | `new PagedComposition<VM>(view, 20)`, no change                                                      |
| Python     | `__iter__`, and `on_collection_changed -> rx.Observable[CollectionChangedEvent]`                                                                   | `PagedComposition(view, 20)`, no change                                                              |
| TypeScript | `[Symbol.iterator]()`, and `get collectionChanged(): Observable<CollectionChangedEvent>`                                                           | `new PagedComposition(view, 20)`, no change                                                          |
| Swift      | `public var collectionChanged: AnyPublisher<CollectionChangedEvent, Never>`                                                                        | `convenience init(sourceFiltered: FilteredCompositeVM<TVM>, pageSize: Int = 0)`                      |
| Rust       | `pub fn visible_changed(&self) -> ValueStream<()>`                                                                                                 | `PagedComposition::from_filtered(&view, page_size)`, `from_filtered_with_hub(&view, page_size, hub)` |

Rust names the stream `visible_changed` because the other Rust types return a
`MessageHub` from `collection_changed()`.

## 3. Why

- **The `Reset` shape already exists.** The C#, Python and TypeScript pagers
  already observe that shape. The view can reuse it, so no pager gains a new
  source shape.
- **A `Reset` per recompute fits the pager.** A pager needs to re-read `Visible`
  when the projection changes. It does not need to re-read on a cursor move.
- **The pager has no `Current`.** The ADR-0201 §2.1 rule, that a refilter never
  moves the current note, holds by construction: a pager reads and changes no
  `Current` (rule 5).
- **The stage order is fixed.** Filter comes before page, as chapter 21 §7.1
  prescribes. The ordering comparer belongs to the view, so the pager pages the
  sorted `Visible` without a separate sort stage.

## 4. Rejected alternatives

- **A new filtered-view source shape in every pager.** C#, Python and TypeScript
  would duplicate a shape they already observe.
- **The pager follows `Changed`.** It would re-publish `Items` on every cursor
  move.
- **A `Reset` only when `Visible` changed by identity.** Rust computes
  `visible()` on read and keeps no snapshot to compare. A redundant `Reset`
  costs one re-read.
- **No chain.** Callers keep a factory source plus the #1628 refresh, and every
  application keeps its copy step.
- **An ordering contract for `SearchableState` plain items.** No in-repo consumer
  needs it, and a factory source sorts plain rows today.
- **A stable C# page collection for list binding.** #1630 rebuilds the C#
  flagship list and may propose one with its own evidence.

## 5. Consequences

- The C# view gains `IReadOnlyCollection<VM>` and `INotifyCollectionChanged`.
  Python and TypeScript gain iteration and a `Reset` stream. Swift and Rust each
  gain a pager constructor and a `Reset` stream.
- `Changed` keeps its triggers and its count. The existing `COMP` and `COL`
  tests pass unchanged.
- A pager over a view re-reads `Visible` once per recompute, so a refresh costs
  one re-read.
- The Rust companion's copy step is removed. Its tests pass unchanged.
- The ordering sub-issue changes the order of `Visible`, not the shape of the
  `Reset` stream. Its pager needs no change.

## 6. Relations

- **ADR-0070.** This ADR extends it. The predicate, the cursor policies and the
  `Changed` triggers are unchanged.
- **ADR-0023.** This ADR extends it. The filtered view joins the source shapes
  that the pager observes.
- **ADR-0201 §2.1.** Rule 5 preserves it by construction.
- **ADR-0014.** `SearchableState` keeps its own filter contract. This ADR adds
  no ordering to it.
