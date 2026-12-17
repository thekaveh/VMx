# ADR 0373 — No streaming resource type; streamed results bind to a component view-model

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0100](0100-async-resource-vm.md), [ADR-0199](0199-async-resource-loader-cancellation-restores-the-stable-state.md), [ADR-0303](0303-async-resource-reset-intent.md), #389, #323, #1712, #1710.

## 1. Context

Spec chapter 23 §1 says `AsyncResourceVM` presents one value from a loader that returns once. §4
gives `reset()` as an intent that returns the resource to Idle and keeps no items. §7 says a
cancelled initial load returns to Idle, so the partial result is lost. Two consumers keep the
partial result on Stop, and each writes its own loop. The issue asked for a bounded design or a
recorded rejection.

## 2. Decision

1. VMx ships no streaming resource type, chunk loader or stream option on `AsyncResourceVM`.
   `AsyncResourceVM` presents one value (spec 23 §1).
1. A multi-item source binds to a component view-model whose model is an immutable snapshot of
   status, items and error.
1. Stop ends the stream and keeps the items that arrived; reset and a new start clear them. This
   differs on purpose from spec 23 §7, where a cancelled initial load returns to Idle.
1. The view-model keeps a bounded number of items and releases each owned item once when it leaves,
   including at disposal.
1. Each start, stop or reset supersedes the previous run: its signal is aborted, and a late item is
   released, never shown.
1. The checked TypeScript recipe in `state-reactive-helpers.md` §6.5.3.8 shows rules 2 to 5. Every
   flavor applies them with its native async sequence and cancellation.

**Why:**

- The recipe is about seventy-five lines on the component view-model with no VMx internals. Its
  four tests cover the bound with release, a failure that keeps partial items, Stop that keeps items
  and aborts the source while reset clears them, and a restart that releases a late item of the
  previous source.
- A streaming mode inside `AsyncResourceVM` would need a second state model, and spec 23 §7 would
  turn a stopped first load into Idle and lose the partial result.

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- `state-reactive-helpers.md` gains §6.5.3.8.
- The recipes of #1712 and #1710 build on rule 3.

## 4. Rejected alternatives

- **A `StreamingResourceVM` in five flavors.** It adds a primitive, a chapter and conformance IDs for
  about seventy lines, when status names, bounds and Stop rules differ between a log tail and
  generated text.
- **A chunk loader on `AsyncResourceVM`.** It overloads the one-value Ready and Error shape, and
  spec 23 §7 would turn a stopped first load into Idle and lose the partial result.
- **Stream operators in VMx (buffer, throttle, window).** Each flavor's reactive or async library
  already has them.
