# ADR 0333 — FilteredCompositeVM gains first, last and wrap moves

- **Status:** Accepted
- **Date:** 2026-12-13
- **Spec version:** 3.30.0 (chapter 06 §9 and §10; chapter 12 `COMP-062` to `COMP-065`)
- **Extends:** [ADR-0207](0207-rust-filtered-views-and-heterogeneous-tree-walks.md),
  whose open `Changed` conformance ID `COMP-065` closes. Related:
  [ADR-0201](0201-notes-showcase-interaction-and-theme-policies.md),
  [ADR-0305](0305-filtered-view-paging-source.md),
  [ADR-0306](0306-filtered-view-comparer.md), #620, #2177.

## 1. Context

Keyboard list navigation needs Home, End and an optional wrap at the ends.
`FilteredCompositeVM` (chapter 06 §9) offers only next and previous visible
moves, so a host reads `Visible`, computes the first or last index and calls
`SetCurrent`. The Rust notes sample hand-writes that stepper (#620).

The existing moves start at the first visible item and clamp at the ends, and
`SetCurrent` fires `Changed` only when `Current` changes. No conformance ID pins
the start rule or the `Changed` rule. `COMP-034` pins clamping only, and
ADR-0207 §2.1 left the `Changed` ID open, because it needs tests in all five
flavors.

## 2. Decision

Decided in the readiness revision of 2026-12-03. The owner confirms or changes
it when reviewing this pull request.

`FilteredCompositeVM` gains `MoveToFirstVisible()`, `MoveToLastVisible()` and a
settable boolean `Wrap`, default `false`. Chapter 06 §9 states these rules:

1. **Disposal.** A disposed view ignores all four moves. Setting `Wrap` after
   disposal stores the value and has no effect.
1. **Empty projection.** On an empty projection every move sets `Current` to
   null.
1. **First and last.** First selects the visible item at index 0, and last
   selects the item at index `VisibleCount - 1`. Both use the order of `Visible`,
   which is the comparer order when a comparer is set (ADR-0306).
1. **Start.** Next and previous with no current item, or with a current item that
   is not visible, select the first visible item. This holds with and without
   `Wrap`.
1. **Clamp.** Without `Wrap`, next on the last item and previous on the first
   item leave `Current` unchanged.
1. **Wrap.** With `Wrap`, next on the last item selects the first, and previous
   on the first selects the last.
1. **One item.** With one visible item that is `Current`, every move leaves
   `Current` unchanged, also with `Wrap`.
1. **Changed.** Every move assigns through `SetCurrent`. `Changed` fires once when
   `Current` changes and not at all when it stays the same. Setting `Wrap` never
   fires `Changed` and never moves `Current`.
1. **Own current.** Moves read only the view's own `Current`.
1. **No Reset.** A move that changes only `Current` publishes no collection
   `Reset` (ADR-0305: "A change of `Current` alone publishes none").

**Why:** the upstream-candidates plan routes "menu moves with first, last and
wrap" to this issue (`spec/proposals/2026-10-20-upstream-candidates-plan.md`,
line 421). A property is additive in all five flavors: no constructor overload in
C#, no init signature change in Swift, and Rust already has a setter of the same
kind (`set_cursor_policy`). The name `Wrap` and the edge rules match #2177, so one
cursor vocabulary covers both container types. All four moves go through
`SetCurrent`, so `Changed` keeps the rule of chapter 06 §9: it fires for each
effective change and for no other.

## 3. Consequences

- Each flavor adds `MoveToFirstVisible()`, `MoveToLastVisible()` and `Wrap`. The
  existing moves keep their signatures. The results of `COMP-028` to `COMP-037` do
  not change, including clamping without `Wrap` (`COMP-034`) and disposal
  (`COMP-035`).
- Chapter 06 §9 and §10 state the rules. Chapter 12 adds `COMP-062` to
  `COMP-065`, and `COMP-065` closes the `Changed` ID that ADR-0207 §2.1 left open.
- Each flavor needs one passing test per new ID, in its existing filtered
  composite test files.
- Out of scope: the container commands of `CompositeVM`, which #2177 owns; a
  cursor kept on the source composite; and key mapping. Key mapping is a host
  concern (chapter 00 §2). The meaning of `PreserveIfVisible` is #1764, and
  rule 4 holds for any policy.

## 4. Rejected alternatives

- A wrap argument on each move call (`MoveToNextVisible(wrap: true)`): it changes
  two shipped signatures.
- A constructor option: it needs a new C# constructor and a Swift init change for
  a flag that hosts may toggle per menu.
- Moves that start from a selection kept on the source composite (the ADR-0201
  notes samples): the view does not own that selection, so this is out of scope.
- `handleKey`, orientation and Enter/Space mapping (#593 item 8): keyboard
  handling is a host concern (chapter 00 §2).
