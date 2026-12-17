# ADR 0372 — No retry or timeout wrapper; retrying loaders compose with DelayedTask

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0100](0100-async-resource-vm.md), [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md), #388, #323.

## 1. Context

Spec chapter 23 §7 makes `Reload` from `Error` the retry, and a timeout error installs `Error`. Spec
§8 gives the loader no retry count, cached value or validator. `DelayedTask` on an injected scheduler
is available in all five flavors (spec chapter 11 §6, ADR-0219). The issue asked for an opt-in
wrapper or a recorded rejection.

## 2. Decision

1. VMx ships no retry, backoff, jitter or timeout option, wrapper or service. `Reload` from `Error`
   stays the built-in retry (spec 23 §7), and the loader receives no retry count (§8).
1. Automatic retry is loader composition. The resource sees one operation. Cancellation (explicit,
   a newer load, or disposal) aborts the signal, ends a pending wait at once and is never retried.
1. Waits use `DelayedTask` on the injected scheduler (spec 11 §6, ADR-0219), so tests advance
   virtual time. Jitter takes an injected random source.
1. Retry only loaders that are safe to repeat, and only errors that the operation declares
   transient. Without the wrapper a loader makes one attempt.
1. A timeout fails with the flavor's timeout error, which installs `Error` (spec 23 §7). A value
   that arrives after the timeout is passed to the caller's cleanup and never published.
1. The checked TypeScript recipe in `state-reactive-helpers.md` §6.5.3.7 shows rules 2 to 5. Every
   flavor applies them with its scheduler and native errors.

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- `state-reactive-helpers.md` gains §6.5.3.7.

## 4. Rejected alternatives

- **`withRetry` and `withTimeout` options on `AsyncResourceVM`, or exported helpers, in five
  flavors.** They add new API and conformance IDs for about seventy lines whose policy (attempts,
  transient errors, safety to repeat) differs per operation.
- **Passing the attempt number into the loader.** Spec 23 §8 keeps retry state out of the loader.
- **A background retry service, such as retry on reconnect.** There is no consumer, and a scheduled
  `reload()` already covers it.
- **A resilience library (Polly, tenacity, p-retry).** It adds a third-party runtime dependency per
  flavor for a short loop.
