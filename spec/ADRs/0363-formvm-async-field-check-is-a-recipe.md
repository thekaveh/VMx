# ADR 0363 — FormVM validation stays synchronous; an asynchronous field check is a recipe

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no spec text change, no conformance ID)
- **Related:** [ADR-0071](0071-form-validation.md), [ADR-0100](0100-async-resource-vm.md),
  [ADR-0144](0144-formvm-failure-atomic-model-updates.md),
  [ADR-0302](0302-async-resource-refresh-and-ensure-loaded.md), #379, #323.

## 1. Context

FormVM validators are synchronous in all five flavors. A field validator returns a message or
nothing, and the model validator returns a field-keyed map, synchronously. Validation runs at
construction, on an accepted unequal `SetModel`, and on a deny (spec chapter 20 §5). The spec has
no pending, revision or cancellation state for validation.

A remote check, such as "is this name taken?", needs that state. `AsyncResourceVM` already has
latest-start-wins: only the current operation may install success, failure or cancellation state
(spec chapter 23 §6). `DelayedTask` already runs one action after a delay (spec chapter 11 §6.3).
Composed in the view-model that owns the form, they give the asked behavior.

## 2. Decision

1. FormVM validators stay synchronous in every flavor. FormVM gets no asynchronous validator, no
   validation state and no validation revision.
1. A remote check belongs to the view-model that owns the form: an `AsyncResourceVM` runs it, a
   `DelayedTask` debounces it, and the submit command requires a valid form and a check result for
   the current value.
1. A failed check is its own state, never a validation error.
1. The FormVM docs page shows this as a checked recipe ("An Asynchronous Field Check").
1. The question reopens when a consumer shows, with its code, a check that this recipe cannot
   express.

**Why:**

- The recipe gives the asked behavior with shipped code. Each result names the value it checked,
  so an old result never enables submit. The recipe test passes five cases: debounce, an edit that
  disables submit at once, a late result ignored, a pending or failed check that blocks submit, a
  deny that re-checks the reverted name, and nothing published after disposal.
- The FormVM update is synchronous by design: a failing validator fails the update or the
  construction. Asynchronous validators would need a pending state, a revision, cancellation on
  deny, reset and disposal, and approval rules in five flavors.
- No consumer asked, and no example or flavor uses asynchronous validation.

## 3. Consequences

- No library code, public API, spec chapter, conformance ID, version or CHANGELOG changes in any
  flavor.
- The recipe runs in the TypeScript unit suite.

## 4. Rejected alternatives

- **Asynchronous validators on FormVM (`asyncValidators` with a `validationState`).** A new
  transaction state in five flavors, with no consumer.
- **A VMx `AsyncFieldCheck` helper type.** It would wrap `AsyncResourceVM` and `DelayedTask` and add
  no behavior.
- **Writing the remote result into `Errors` through the model validator.** The result arrives after
  the update settles, and "pending" would look like "valid".
