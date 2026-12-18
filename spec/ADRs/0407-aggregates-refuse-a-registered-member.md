# ADR 0407 — An aggregate slot refuses a registered member, and the failed-population cleanup skips it

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 08 §2, chapter 06 §6, `AGG-009`)
- **Extends:** [ADR-0224](0224-failed-population-disposes-unowned-candidates.md)
  Decision rule 2. Related:
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md)
  §2.1 rule 2,
  [ADR-0403](0403-member-registration-refuses-an-owned-view-model.md), #1961.

## 1. Context

An aggregate (`AggregateVM1` to `AggregateVM6`, chapter 08) fills fixed slots
from factories. Its ownership preflight refuses a component that already has a
parent. A population that fails before its commit disposes the candidates that
nobody owns, and skips a candidate that has a parent, one that another
ownership transaction holds, and an owner on the aggregate's ancestor chain
(ADR-0224 Decision rule 2). The `CompositeVMOf` projection shares this cleanup.

ADR-0403 makes each member record the view-model that registered it with the
member-disposal helper (the owner link). A member still has no parent link. So
the preflight accepted a member into a slot, and a successful population gave
the member a second owner. When a later factory failed, or the preflight
refused another candidate, the cleanup disposed the member while its owner
still held it. The #1961 reproduction (case D) printed `D m: DISPOSED` in
Python and `D m: Disposed` in TypeScript.

## 2. Decision

1. The fixed aggregate slot preflight refuses a view-model that has an owner
   link, before it changes any slot, with the error that it raises for a
   component that already has a parent: `InvalidOperationException` in C#,
   `ValueError` in Python, `Error` ("already owned") in TypeScript,
   `ContainerOwnershipError.inconsistentParent` in Swift, and
   `VmxError::InconsistentParent` in Rust. C# and Python name the owner in the
   message ("it already has an owner", "already has an owner").
1. The failed-population cleanup of ADR-0224 Decision rule 2 also skips a
   candidate that another view-model registered as its member. The rule covers
   aggregate `construct()` and `reconstruct()` and the `CompositeVMOf`
   projection, including its refused attach step (ADR-0286).
1. Both checks read the owner link of the ownership identity, so a forwarding
   decorator and the view-model it wraps are refused and skipped together.
1. Swift factories cannot throw, so Swift applies rule 2 to a refused
   preflight only. A Rust factory fails by panicking: the cleanup skips the
   member, and the panic then resumes (ADR-0288). In Rust only a lazy slot
   builds a fresh candidate (ADR-0226).

## 3. Consequences

- Chapter 08 §2 and chapter 06 §6 name the registered member, and `AGG-009`
  covers the refusal and the skip in all five flavors. `AGG-008` is unchanged:
  a fresh candidate is still disposed.
- Each flavor reads the owner link of ADR-0403: Python `_member_owner`,
  TypeScript `memberOwnerOf`, C# `GetMemberOwner`, Swift `_memberOwner`, Rust
  `has_member_owner`. No public API changes.
- #2142 to #2146 add the same refusal for `member(vm)` owners in composite,
  group and hierarchy attach. Through the shared owner link, this change
  already covers those owners for aggregates.

## 4. Rejected alternatives

- A separate error type for a registered member: callers already handle the
  owned-component error, and a second type would split one refusal in two.
- Skip the member in the cleanup only and keep the preflight unchanged: a
  successful population would still give the member a second owner.
