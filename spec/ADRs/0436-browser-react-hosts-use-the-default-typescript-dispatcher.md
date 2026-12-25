# ADR 0436 — Browser React hosts use `RxDispatcher.default()`

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change; examples and docs only)
- **Related:** #144, #1664.

## 1. Context

Each view-model holds a dispatcher with a foreground and a background scheduler
([chapter 11 §1](../11-threading.md)). A React developer found three different answers to the
question which one to use:

- The core calls `RxDispatcher.default()` the default for browsers and Node.
- The React flagship and the TypeScript starters used `RxDispatcher.immediate()`, which the
  core documents for scripts and unit tests.
- The flagship also had its own `ReactDispatcher`, with a microtask foreground. Only its unit
  tests used it. Its header claimed that a synchronous foreground enters React again during a
  commit. That claim was never reproduced.

`default()` and `immediate()` have the same synchronous foreground. They differ only for a
view-model that is built with background construction. The flagship and the starters build
none.

## 2. Decision

A browser React host builds its view-models on `RxDispatcher.default()`: `queueScheduler` in
the foreground and `asyncScheduler` in the background. The host chooses it where it builds its
view-models, as #144 decided. Unit tests may keep `RxDispatcher.immediate()`.

`@thekaveh/vmx-react` exports no dispatcher, and the flagship's `ReactDispatcher` is deleted.

## 3. Consequences

- The React flagship and both TypeScript starters use `RxDispatcher.default()`. Their behavior
  does not change.
- The React integration page answers the question in §9.8.8.
- No library code, default, conformance ID or public API changes.

## 4. Rejected alternatives

- **`RxDispatcher.immediate()`.** It runs background construction inline, which blocks the
  browser from painting.
- **A microtask foreground, as in `ReactDispatcher`.** It moves each foreground delivery, such
  as the selection of a composite, after the event handler that caused it. React already
  batches the updates of one event.
- **A dispatcher from `@thekaveh/vmx-react`.** The core already has the recommended one.
