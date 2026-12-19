# ADR 0334 — FormVM gains IsApproving and TryApproveAsync

- **Status:** Accepted
- **Date:** 2026-12-13
- **Spec version:** 3.30.0 (chapter 20 §2, §5.3 and §11; chapter 12 `FORM-051` and `FORM-052`)
- **Extends:** [ADR-0143](0143-formvm-single-flight-approval.md). Related:
  [ADR-0087](0087-formvm-reset-on-approved.md),
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md), #365, #323.

## 1. Context

A `FormVM` admits one approval at a time (ADR-0143, chapter 20 §5.3). A refused
approval and a saved one both return normally from `ApproveAsync`, so a caller
cannot tell them apart. A view cannot bind a "saving" state either. Chapter 20
§5.3 ends with "This section adds no public member. A bindable submission state
is left to future work", and ADR-0143 deferred `IsApproving` to #365.

Every flavor already holds the in-flight mark that admission sets. The notes
showcase rebuilds "did this call save?" by hand in four forms (TypeScript, C#,
Python and Swift), from an admission counter and an `OnApproved` subscription.
Each application derives both answers from private timing.

## 2. Decision

Decided in the readiness revision of 2026-12-03. The owner confirms or changes
it when reviewing this ADR in the pull request.

1. **`IsApproving` is a read-only member**: C# `bool IsApproving`, Python
   `is_approving`, TypeScript `isApproving`, Swift `isApproving`, Rust
   `is_approving()`. It is `true` from admission until settlement, read under
   the same lock as the approve predicate, and `false` after disposal. It has no
   change channel of its own. `ApproveCommand.CanExecuteChanged` already fires at
   admission and at settlement (chapter 20 §5.3), and a binding re-reads it there.
1. **`TryApproveAsync` runs the same admission and settlement as `ApproveAsync`.**
   It resolves `true` only when this call's persister completed and its
   post-persist commit was applied, and `false` otherwise: when the call was
   refused (disposed, invalid, or another approval in flight), when it was
   released before its persister started, when disposal suppressed the commit, or
   when a reset supersedes this call's commit (chapter 20 §5.6), which leaves the
   commit unapplied. Its failures throw exactly as `ApproveAsync` does.
   Signatures: C# `Task<bool> TryApproveAsync()`, Python
   `async def try_approve_async(self) -> bool`, TypeScript
   `tryApproveAsync(): Promise<boolean>`, Swift
   `@discardableResult func tryApproveAsync() async throws -> Bool`, Rust
   `fn try_approve(&self) -> VmxResult<bool>`.
1. **Rust nested call.** A nested `try_approve`, made inside an update callback,
   is queued for the outermost update as `approve` is today, and returns
   `Ok(false)`. ADR-0009 records this divergence.

**Why:**

- Chapter 20 §5.3 deferred the bindable state, and the state already exists in
  every flavor (Context).
- A `bool` is the smallest answer that serves the caller. "Committed" is the
  moment the save became the form's state. A later observer disposal does not
  undo it.

## 3. Consequences

- `ApproveAsync`, `ApproveCommand`, `OnApproved`, `ApproveErrors` and every
  `FORM-*` test keep their behavior.
- The TypeScript notes showcase drops its hand-written admission counter and
  calls `tryApproveAsync`. The C#, Python and Swift showcases are unchanged, and
  a follow-up may migrate them.
- ADR-0009 gains a row for the Rust nested `try_approve` result.

## 4. Rejected alternatives

- **A receipt object with the captured model or revision.** `OnApproved` already
  delivers the persisted model.
- **A cancellation token passed to the persister.** ADR-0087 kept the persister
  signature.
- **A refusal reason (invalid, in flight, disposed).** No consumer needs to tell
  them apart. `IsValid` and `IsApproving` answer it.
- **Queueing a refused call.** It changes the single-flight rule of ADR-0143.
- **A separate failure type for a commit failure after persisting.** Docs
  guidance instead.
- **A hub `PropertyChangedMessage` for `IsApproving`.** `FormVM` publishes no hub
  messages for `IsDirty` or `IsValid` either (chapter 20 §8).
