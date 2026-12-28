# ADR 0474 — `ExpandableState` delivers nested changes in order

- **Status:** Accepted (extended by ADR-0509)
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 05 §8 and §9; chapter 12 `EXP-011`)
- **Extends:** [ADR-0015](0015-expand-collapse-state.md). Related:
  [ADR-0164](0164-tree-selection-helper.md),
  [ADR-0206](0206-rust-public-surface-parity.md),
  [ADR-0324](0324-selection-set.md),
  [ADR-0449](0449-choice-state.md), #3150.

## 1. Context

A subscriber of `IsExpandedChanged` can call a verb while it receives a value. In C#,
Python, TypeScript and Swift the helper sent the new value at once, inside the first
delivery. The later subscribers then received the new value first and the old value last. A
view that shows the last value showed the wrong state. Rust delivered both values in order.
`ChoiceState`, `SelectionSet` and `TreeSelection` already make such a change wait.

## 2. Decision

1. A change that a subscriber makes sets `IsExpanded` at once. Its value waits until the
   first value has reached every subscriber, as in `ChoiceState`
   ([chapter 05 §8](../05-component-vm.md)).
1. `EXP-011` tests the rule in every flavor. Rust changes no library code.
1. C#, Python and Swift guard the waiting changes with a lock. The spec does not limit this
   helper to one thread, and before this decision a change on another thread always
   delivered its value. Without the lock, such a change could be lost or arrive out of
   order.
1. A disposal inside a delivery completes the stream once. C#, Python, TypeScript and Swift
   drop the changes that wait. Rust delivers them first, because a `ValueStream` queues its
   completion after the values that it accepted.

## 3. Consequences

- A nested verb call now returns before its value is delivered. The commands of
  chapter 05 §8.1 still raise `CanExecuteChanged` once per change, in the same order.
- A change on another thread during a delivery returns before its value is delivered, and
  the thread that delivers sends the value. The lock does not make the other members of the
  helper thread-safe.
- The Rust `expanded_changed()` hub keeps its order: the message of a change that an
  `expansion_changes()` subscriber makes comes before the message of the first change.
- `ValueChanged` of `DerivedProperty` and `ActiveChanged` of `DiscriminatorVM` do not change.

## 4. Rejected alternatives

- **Tell subscribers to read `IsExpanded` and not to trust the value.** Every subscriber
  would need the warning, and the other helpers already keep the order.
