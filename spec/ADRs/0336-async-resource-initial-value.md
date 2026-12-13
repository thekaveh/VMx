# ADR 0336 — An async resource VM can start in Ready from an initial value

- **Status:** Accepted
- **Date:** 2026-12-13
- **Spec version:** 3.30.0 (chapter 23 §3, §8 and §9; `ARES-018` and `ARES-019`)
- **Extends:** [ADR-0100](0100-async-resource-vm.md). Related:
  [ADR-0228](0228-discard-retry-cancel-restores-the-stable-state.md),
  [ADR-0296](0296-async-resource-vm-is-constructor-only.md) and
  [ADR-0302](0302-async-resource-refresh-and-ensure-loaded.md).

## 1. Context

`AsyncResourceVM<T>` always starts in `Idle` (chapter 23 §2), and `Ready` is
reached only through a load. A view-model that already holds a value, for
example from a bootstrap fetch, therefore cannot show that value through the
resource. It keeps a fallback field beside the resource and picks between the
two in every reader. A study of one private production client found this
pattern; the study is summarized in `spec/proposals/2026-11-15-registered-reactive-state.md`
§8.1.

## 2. Decision

Construction takes an optional initial value, called a seed, under these rules:

1. With an initial value `v`, the state and the stable state are `Ready(v)` at
   construction. Construction calls no loader and publishes no notification.
1. Command eligibility follows the state (chapter 23 §4): load is disabled,
   reload is enabled and cancel is disabled. The first new value comes from a
   reload.
1. The seed is an accepted value. `DiscardPrevious` relinquishes it at reload
   start, and a cancel then restores `Idle`. `RetainPrevious` keeps it in
   `Loading` and `Error`, and a cancel restores `Ready(v)`.
1. With `cleanupValue`, the seed is one ownership unit, transferred when
   construction returns. It is cleaned exactly once: when discarded at reload
   start, when a newer success replaces it, when `Reset` releases it, or at
   disposal. If construction throws, VMx does not clean it.
1. The presence of the option decides seeding, not its value. A `null`, `None`
   or `undefined` seed is legal when `T` admits it, and gives `Ready`.
1. Without the option, behavior is unchanged, and `ARES-001` to `ARES-017`
   still hold.

The state type, the intents, and the transition rules of chapter 23 §5 to §10
do not change. The seed only sets the first state. Each flavor exposes the seed
through the form in the table below, and the five forms have the same
behavior.

| Flavor     | Addition                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| C#         | An overload `AsyncResourceVM(string name, T initialValue, Func<CancellationToken, Task<T>> loader, IMessageHub hub, IDispatcher dispatcher, string hint = "", AsyncResourceRetention retention = DiscardPrevious, Action<T>? cleanupValue = null)` whose body sets the state and the stable state to `Ready(initialValue)`. The seed is the second parameter, so no existing call becomes ambiguous, also when `T` is `string`. |
| Python     | A keyword-only `initial_value: T \| _Unset = _UNSET` on `__init__`. `_Unset` is a private one-member `enum.Enum` and `_UNSET` its member, so `None` stays a legal seed. When given, both `_state` and `_stable_state` are `AsyncResourceReady(initial_value)`.                                                                                                                                                                  |
| TypeScript | `readonly initialValue?: T` in `AsyncResourceVMOptions<T>`. Presence is decided with `"initialValue" in options`, because `exactOptionalPropertyTypes` is set, and both `#state` and `#stableState` become a frozen `Ready` state.                                                                                                                                                                                              |
| Swift      | A `public convenience init(name:initialValue:loader:hub:dispatcher:hint:retention:cleanupValue:)` that calls the designated initializer, then sets `currentState` and `stableState` to `.ready(initialValue)`. The class is `final`, so the designated initializer does not change.                                                                                                                                             |
| Rust       | `with_initial_value(name, hint, hub, dispatcher, loader, initial_value, retention, cleanup)` in the `impl<T, D>` block. It takes a hint because the seeded forms of the other four flavors accept one. The body of `with_hint` moves into a private `build` function that takes an `Option<T>`, and `with_hint` and `with_initial_value` call it.                                                                               |

## 3. Consequences

- A seeded VM starts in `Ready` with no load and no notification. A view-model
  that keeps a fallback field can remove it.
- The seed follows the rules of an accepted value. Retention, cleanup, `Reset`
  and disposal handle it without a new cleanup path.
- `ARES-001` now covers an unseeded VM. `ARES-018` covers the seeded start, and
  `ARES-019` covers the seed under retention and cleanup.
- Each flavor adds one optional constructor form and tests for the two new IDs.
  Existing calls compile and behave as before.
- This ADR does not bump the spec version. Version 3.30.0 is the current
  version in `spec/VERSION`.

## 4. Rejected alternatives

- **A builder.** ADR-0296 keeps construction constructor-only, and chapter 23
  §3 says that no flavor offers a builder. One optional argument does not need
  one.
- **A seeded `load()`.** A `load` that installed a given value without calling
  the loader would change `ARES-001` to `ARES-004`, which tie load to `Idle` and
  to the loader call. It would also move the first state from construction to a
  command.
