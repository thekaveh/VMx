# ADR 0371 — No request-sharing helper; loaders share in-flight requests

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0100](0100-async-resource-vm.md), [ADR-0199](0199-async-resource-loader-cancellation-restores-the-stable-state.md), #387, #323.

## 1. Context

`AsyncResourceVM` owns one loader and at most one operation. Two view-models that load the same key
at once therefore load twice, and no flavor ships a helper that shares one in-flight request. Spec
chapter 23 §1 keeps a cache out of the resource. §7 says a shared request that another owner cancels
settles the resource, and §9 forbids transferring one independently owned resource twice when
cleanup is used. The issue asked for a single-flight lease helper or a recorded rejection.

## 2. Decision

1. VMx ships no request-sharing type, option or spec rule. `AsyncResourceVM` keeps one loader and at
   most one current operation.
1. An application shares a request inside its loaders. A caller that leaves ends its own loader with
   the flavor's native cancellation signal (spec 23 §7). Its view-model restores its stable state,
   and the other callers keep waiting.
1. The shared work is cancelled only when the last caller leaves. An entry lives only while a caller
   waits. Nothing is cached.
1. Share only values that need no `cleanupValue` (spec 23 §9). To share an owned resource, share its
   data and build one resource per loader.
1. The checked TypeScript recipe in `state-reactive-helpers.md` §6.5.3.6 shows rules 2 to 4. Every
   flavor applies them with its native signal.

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- `state-reactive-helpers.md` gains §6.5.3.6.
- The reference-counted lease that #1689 assumed is not a VMx type. #1689 uses the recipe's caller
  count, or defines its own count in its scene package (#1687).

## 4. Rejected alternatives

- **A lease provider, `flights.acquire(key, load)`, in every flavor.** It adds new API and conformance
  IDs in five flavors for about forty-five lines of application code, plus a retention policy that
  spec 23 §1 keeps out.
- **A share-key option on `AsyncResourceVM`.** It breaks the one-loader rule and hides a process-wide
  map.
- **One promise or task handed to several view-models.** The first caller that cancels aborts the
  others.
- **Reference-counted sharing of values that have `cleanupValue`.** Copy or lease rules differ per
  resource, and only the application knows them.
