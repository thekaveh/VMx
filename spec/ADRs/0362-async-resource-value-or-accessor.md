# ADR 0362 — A value-or accessor for async resource states

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 23 §2, `ARES-020`)
- **Extends:** [ADR-0100](0100-async-resource-vm.md). Related:
  [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0336](0336-async-resource-initial-value.md), #378, #323.

## 1. Context

`AsyncResourceState<T>` has no one-call read of its value with a fallback in C#, Python or
TypeScript. Consumers wrote that reader by hand, and some hand-written readers dropped a retained
value or treated a carried `null` as absent. The issue also asked for map, match and combine
helpers.

Swift `value` and Rust `value()` already return an optional by shape. C# `Value` returns `default`
when no value is present, so an absent `int` reads as `0`.

## 2. Decision

1. Add a value-or accessor: C# `state.ValueOr(fallback)`, Python `state.value_or(fallback)`, and
   TypeScript `asyncResourceValueOr(state, fallback)`. Swift (`state.value ?? fallback`) and Rust
   (`state.value()` with `Option` methods) keep their existing idiom.
1. The accessor returns the carried value whenever the state's shape carries one, even a null
   value, and the fallback otherwise.
1. No map, match or combine helper is added.

The spec rule is chapter 23 §2 and `ARES-020`. The docs page `state-reactive-helpers.md` shows the
five spellings, and the tests pin the shape rule in every flavor.

**Why:**

- The evidenced need is reading the value with a fallback. The shape follows the state, because
  `T` may itself be null.
- TypeScript states are frozen plain objects. A method would change the public union type and
  break states that consumers build as literals. A function changes no type.
- Swift and Rust already decide presence by shape, so they add nothing.
- Map, match and combine have no consumer evidence. A projection is the accessor plus a function
  call. Every flavor already matches exhaustively on the status, and a combine needs precedence and
  error-aggregation rules that nobody asked for.

## 3. Consequences

- Three flavors gain one member each. No state type, notification or conformance ID other than
  `ARES-020` changes.
- Map, match and combine stay out of the API.

## 4. Rejected alternatives

- **`mapResourceValue(state, f)`.** No consumer. A mapped snapshot is a state object that nothing
  publishes.
- **`matchResource(state, handlers)`.** The language's `switch` or `match` already covers it.
- **`combineResourceStates(left, right, policy)`.** No consumer, and a large policy surface.
- **A `valueOr` method on TypeScript state objects.** It changes the public type.
- **A `current` property on the view-model.** It collides with the composite `current`, and a getter
  is not announced by its own name (spec 23 §2).
