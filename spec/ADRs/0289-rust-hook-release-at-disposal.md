# ADR 0289 — Rust view-models release their stored hooks and composite callbacks at disposal

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 02 §2.2). The spec version does not move.
- **Related:** [ADR-0203](0203-rust-lifecycle-errors-hook-methods-and-stored-walks.md), #1587, #750, #1605.

## 1. Context

A Rust view-model stores its lifecycle hooks, and a `CompositeVm` its current selector and
`on_current_changed` callback, in shared state that `dispose()` never cleared. A hook that captures a
clone of its own view-model forms a reference cycle, so the view-model, its model and its
subscriptions were never freed. A probe at `df169610` showed the model kept alive after `dispose()`
and the last drop: a component with an `on_construct` capture kept one reference, and a composite with
an `on_current_changed` capture kept one reference.

## 2. Decision

1. Each Rust view-model releases its stored `on_construct`, `on_destruct` and `on_dispose` hooks when
   disposal completes, and drops a hook set after that. `CompositeVm` (and through it
   `ForwardingCompositeVm`) releases its `set_current_selector` and `on_current_changed` closures the
   same way. `AsyncResourceVm` releases its `on_dispose` hook. No lock is held while a closure is
   dropped, because its captures may run `Drop` code.
1. A hook keeps its signature, with no view-model argument. This follows the #1587 decision: builder
   callbacks get no view-model argument, and a hook set on the built view-model reaches it. A hook may
   capture a clone of its view-model, because `dispose()` breaks the cycle.
1. No public weak view-model handle is added now. The `then` rustdoc that recommended "a weak handle"
   is corrected. A later issue may add one with a consumer that must free a view-model without calling
   `dispose()`.

## 3. Consequences

- `Disposed` is terminal (spec 02 §1), so no stored closure can run after disposal completes. Releasing
  them changes no specified behavior.
- No public signature changes; the rustdoc of the 34 hook, selector and callback setters states the
  release rule.

## 4. Rejected alternatives

- A hook argument (`on_construct_with(|vm| ...)`). It breaks or duplicates every hook setter, and #1587
  rejects it for all flavors.
- A public weak handle per view-model type. About fifteen families would each get a new public type,
  for a drop-without-dispose case that no reported consumer needs.
- Documentation only. The cycle would remain after `dispose()`.
