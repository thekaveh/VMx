# ADR 0389 — No reducer type or store adapter; reducer-style view-models are a recipe

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** #406, #323, #79, #409.

## 1. Context

- The building blocks exist: `ComponentVMOf` publishes `model` only when the reference changes and ignores assignments after disposal (`langs/typescript/src/components/componentVMOf.ts:83-96` at `3f9583bb`). That gives one publication per changed state and no late mutation.
- The recipe is about 40 lines of view-model plus the application's reducer. Its 5 tests pass at `38e86db7` (scratch worktree): one publication per change and none for a no-op; previous snapshots unchanged; a subscriber's dispatch queued; a throwing reducer leaves the state unchanged; a stale result and a post-dispose result ignored.
- Message payloads stay identity-only: `PropertyChangedMessage` has `sender`, `senderName` and `propertyName` (`langs/typescript/src/messages/propertyChanged.ts:11-13`). #79 (closed as not planned on 2026-07-10) declined implicit old and new values and mutation history.
- The issue itself says to prefer the recipe unless pilots show repeated glue; no pilot or consumer exists.

## 2. Decision

1. VMx ships no reducer type, store adapter or action log. `PropertyChangedMessage` keeps sender and property identity only, and #79's rejection of implicit mutation history stands.
1. A reducer-style view-model keeps its state in one immutable `ComponentVMOf` model and changes it only through a pure reducer, `(state, action) => [state, effects]`, that does no I/O, reads no clock and never mutates a snapshot.
1. Actions apply one at a time in dispatch order; a reentrant dispatch is queued. A reducer that throws leaves the state unchanged, drops the queue and rethrows.
1. Each changed state publishes once; an unchanged state publishes nothing.
1. Effects run outside the reducer and return results as actions. Each result carries the id of its request, so a stale result changes nothing; a result after disposal is dropped.
1. The checked TypeScript recipe in `state-reactive-helpers.md` §6.5.5.4 shows rules 2 to 5; every flavor applies them to its `ComponentVMOf`.

> **Note (corrections since this ADR).** Rule 6 names §6.5.5.4. The reducer recipe is
> §6.5.5.5 of `state-reactive-helpers.md`, as §3 says.

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- `state-reactive-helpers.md` gains §6.5.5.5.
- #409 adds replay of recorded actions on top of this recipe.

## 4. Rejected alternatives

- A `ReducerVM` type in five flavors: new API and conformance IDs for about 40 lines, while state, action and effect types are application-specific.
- An adapter to an existing store (Redux, Zustand, NgRx): a third-party runtime dependency and a second state owner beside the view-model.
- Old and new values on `PropertyChangedMessage`, or an automatic action log: rejected in #79; it would cost every publication in every flavor.
- No-go without a recipe: apps would keep writing the queue, atomicity and stale-result rules by hand.
