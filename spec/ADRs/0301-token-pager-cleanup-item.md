# ADR 0301 — A token pager releases the items it drops and holds through an optional cleanup callback

- **Status:** Accepted
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 21 §6.2 and §8; chapter 12 `COL-079`..`COL-081`)
- **Extends:** [ADR-0273](0273-token-paged-items-are-caller-owned.md) and
  [ADR-0069](0069-token-paged-composition.md). Related:
  [ADR-0261](0261-token-pager-construct-failure.md), #2282, #1627.

## 1. Context

ADR-0273 keeps every item of a token pager with the caller. The pager never disposes
an item, so a caller that disposes items has no signal for when the pager lets go of
one. The four flagship `GlobalSearchVM` types keep a registry of every result they
return. They dispose a result when the pager drops it or when the view-model is
disposed, and they keep that registry in step with the pager by hand.

Spec 23 §9 gives `AsyncResourceVM` an optional cleanup callback with
acquisition-based ownership. This ADR applies the same model to the token pager.

## 2. Decision

1. **Opt-in.** A caller can pass an optional `cleanupItem` callback to the pager.
   Without it, the pager calls no caller code that it did not call before, and
   ADR-0273 holds unchanged.
1. **Ownership units.** With the callback, each item of each fetched page is one
   ownership unit, even when it is reference-identical to another item. A caller
   MUST NOT return an item that the pager still holds, as spec 23 §9 requires for
   cleanup. The pager releases each unit exactly once, when the unit is
   displaced by a replacing refresh, when it is fetched but not committed (a refresh
   that keeps the accumulator, a stale, failed or post-dispose operation, or an
   auto-construct that rolled back), or when the pager is disposed while it holds the
   unit.
1. **Timing.** The callback runs after the notification steps of the operation that
   releases the unit, outside any lock that the pager holds. An item therefore never
   reaches the callback while the collection still exposes it. An operation that
   publishes no notification, such as one whose page is not committed, runs the
   callback when it ends.
1. **Once.** A unit is released at most once. A repeated `dispose()` releases nothing.
1. **Failure isolation.** A callback that fails skips no later unit and no later step,
   and it does not change the outcome of the operation. The failure is handled as in
   spec 23 §9: best-effort and isolated.
1. **Ownership stays with the caller.** The pager never disposes an item by itself.
   The callback is the caller's release. Every other ADR-0273 rule holds in every
   flavor, with or without the callback.

## 3. Consequences

- The change is additive in behavior. Callers that pass no callback see no change.
- Each flavor takes the callback in its idiom: a Python `cleanup_item` keyword, a
  TypeScript `cleanupItem` option, a C# constructor parameter, a Swift `cleanupItem:`
  argument on a new designated initializer (the current initializer stays as a
  convenience initializer, so existing calls compile), and a Rust
  `with_cleanup_item` builder method.
- The C# constructor gains a parameter, so its public signature changes in the
  unreleased 3.x source. The C# API baseline records that change.
- Callback failures stay silent, as in spec 23 §9. A reporting route for them is
  outside this ADR.
- The four flagship `GlobalSearchVM` types can delete their registries (#1627, PR 2).

## 4. Rejected options

- **Dispose the held items at `dispose()` by default.** ADR-0273 rejects this: a caller
  can still show or share an item. The opt-in callback leaves that choice with the
  caller.
- **Run the callback before the notification steps.** A `Reset` is the point where the
  collection stops exposing a displaced item. A callback that disposed the item earlier
  would dispose an item that a subscriber still reads during the notification.
- **Propagate a callback failure.** The failure would fail a load or refresh that has
  already committed, and it would stop the release of the later units, which leaks them.
- **Skip a unit whose item the accumulator still holds.** Item identity is not
  comparable across flavors: Rust items are values, not references. The skip would also
  hide a caller that returns a held item, which the rule above forbids, so the caller
  error would go undetected.
