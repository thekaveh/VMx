# ADR 0477 — A Rust filtered view keeps its comparer when a new one panics

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 06 §9; chapter 12 `COMP-059`)
- **Amends:** [ADR-0306](0306-filtered-view-comparer.md) (Decision rule 6). Related:
  [ADR-0307](0307-filtered-view-public-refresh.md), #1794, #3149.

## 1. Context

In C#, Python and TypeScript, a comparer that throws in the setter leaves the previous
comparer, `Visible` and `Current` in place ([chapter 06 §9](../06-composite-vm.md)). The Rust
`set_order` stored the new comparer before it ordered the items. A comparer that panicked
reached the caller and left the visible items as they were, but the view kept it. A later
`refresh()` then panicked again. ADR-0306 and `COMP-059` left Rust out of the clause without a
reason.

## 2. Decision

1. The Rust `set_order` stores the comparer only after it ordered the items. When the comparer
   panics, the panic resumes on the caller. The view keeps the previous comparer, `visible()`
   and `current()`, and it sends nothing.
1. The failure clause of `COMP-059` names Rust. Swift stays out of it, because a Swift comparer
   cannot throw.

## 3. Consequences

- The four flavors whose comparer can fail follow one rule.
- A panic in the Rust builder call `with_order` still leaves the new comparer in a view that a
  clone shares. The rule covers the setter only, as in ADR-0306.

## 4. Rejected alternatives

- **Mark Rust as a variant in the catalog.** The difference had no reason, and the change is
  small.
