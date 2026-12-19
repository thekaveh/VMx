# ADR 0308 — `PagedComposition` gains page commands and an explicit refresh

- **Status:** Accepted
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 21 §5.1, §5.2, §5.6 and §8; chapter 12 `COL-086` and `COL-087`)
- **Extends:** [ADR-0023](0023-paging-capability-and-paged-composition.md). Related:
  [ADR-0159](0159-expandable-state-commands.md),
  [ADR-0168](0168-swift-and-rust-paged-composition-page-a-stored-copy.md),
  [ADR-0214](0214-collection-paging-keyed-add-and-aggregate-gate-rules.md),
  [ADR-0251](0251-paged-composition-moves-clamp-a-stale-index.md),
  [ADR-0305](0305-filtered-view-paging-source.md), #1628.

## 1. Context

`PagedComposition<TVM>` (chapter 21 §5) exposes its four page moves as methods
and ships no commands. Each notes flagship builds the same four relay commands
by hand: four builders, four predicates and a trigger in each view model. The
TypeScript flagship once shipped them without predicates or triggers, so its
page buttons never disabled.

A pager over a factory source has no call that reports a source change. C#,
Python and TypeScript read a live source that the pager does not observe
(chapter 21 §5.2). A caller that needs the index clamped after the source
shrinks assigns `CurrentPageIndex` to itself. The setter clamps the index, but
it publishes nothing when the clamped index is unchanged. In Python, a source
that shrinks from 4 pages to 2 with the index at 0 leaves the page count
changed and no notification published.

Swift and Rust page a stored copy (ADR-0168). Their `setSource(_:)` and
`set_source` already clamp the index and publish the page count, the index when
it changed, and the items. A refresh call would have no source to re-read.

## 2. Decision

1. **Page commands, all five flavors.** Each pager exposes four relay commands.
   C# has `MoveToFirstPageCommand`, `MoveToPreviousPageCommand`,
   `MoveToNextPageCommand` and `MoveToLastPageCommand`, each a property of type
   `RelayCommand`. Python has `move_to_first_page_command` and its three
   siblings, as properties. TypeScript and Swift have `moveToFirstPageCommand`
   and its siblings, as properties. Rust has `move_to_first_page_command(&self) -> RelayCommand` and its siblings, in the shape of `ExpandableState`'s
   expand command (ADR-0159).
1. **Predicates.** The first and previous commands are enabled when
   `CurrentPageIndex > 0`. The next and last commands are enabled when
   `CurrentPageIndex < PageCount - 1`. Each command's task calls the matching
   move call.
1. **Trigger.** Each command's trigger is the pager's own notification of
   `CurrentPageIndex` and `PageCount` (chapter 21 §5.7), in the flavor casing.
   C# feeds an internal `Subject<Unit>` from `OnPropertyChanged` for those two
   names. Python filters `on_property_changed` to `current_page_index` and
   `page_count`. TypeScript filters `propertyChanged` to `currentPageIndex` and
   `pageCount`. Swift filters `propertyChanged` to those names and maps each to
   `Void`. Rust uses a private `MessageHub` that the pager owns and that
   receives the same two notifications. It never uses the hub that the caller
   passes to `with_hub`, which carries unrelated messages.
1. **Lifetime.** A command is built on its first read and cached, as
   `ExpandableState` does (ADR-0159). `Dispose()` disposes every built command
   before it completes the pager's change stream. After disposal, a read returns
   a disposed, inert command, and the moves stay inert (ADR-0214).
1. **Refresh, C#, Python and TypeScript.** C# has `public void Refresh()`,
   Python has `def refresh(self) -> None`, and TypeScript has `refresh(): void`.
   The method runs the observed-source handler (`OnSourceCollectionChanged`,
   `_on_source_mutated` and `#onSourceMutated`). It re-reads the source, clamps
   the index, and publishes `PageCount`, then `CurrentPageIndex` when it changed,
   then `Items`. After disposal it changes nothing and publishes nothing.
1. **No refresh in Swift or Rust.** They page a stored copy (ADR-0168), so
   there is no source to re-read. `setSource(_:)` and `set_source` already clamp
   and publish, and their refresh tests shrink the source with those calls.

## 3. Why

- **The commands follow two helper-owned precedents.** `ExpandableState`
  (ADR-0159) and `TokenPagedComposition`'s `LoadMoreCommand` and
  `RefreshCommand` (chapter 21 §6.1) both expose commands that the helper owns.
- **The refresh is a delivered source change.** A C#, Python or TypeScript
  refresh runs the path that an observed change already runs (§5.5 and §5.7),
  so no new publication rule is needed. Swift and Rust already have that path
  through `setSource(_:)` and `set_source`.
- **The trigger names the two properties that the predicates read.** A trigger
  on every notification would raise `CanExecuteChanged` for `Items`-only changes
  that cannot change any predicate.

## 4. Rejected alternatives

- **A refresh in Swift and Rust.** Neither flavor has a live source to re-read,
  so the call would duplicate `setSource(_:)` and `set_source`.
- **Triggering the Rust commands from the caller's hub.** The hub carries
  unrelated messages, so the commands would re-evaluate on those too.
- **A public C# `IObservable` change stream for the trigger.** The trigger does
  not need a public stream, and a public stream is out of scope.

## 5. Consequences

- Each pager gains four commands. C#, Python and TypeScript gain one public
  refresh member. The move methods, the existing notifications, `COL-016` to
  `COL-021`, `COL-031`, `COL-074` and the inert-after-disposal rule are
  unchanged.
- A command's enabled state is re-evaluated only when the pager publishes
  `CurrentPageIndex` or `PageCount`. A source change that the pager does not
  observe therefore reaches a command at the next publication or refresh.
- The self-assignment idiom is replaced by `refresh()` at its call sites.
- The new IDs `COL-086` (commands) and `COL-087` (refresh) need a test in each
  catalog-complete flavor before the spec-discipline check passes.
- The public API baselines of the flavors that add members change in the
  implementing pull request (CONTRIBUTING §2.8).
