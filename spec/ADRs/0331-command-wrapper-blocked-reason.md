# ADR 0331 — Command wrappers forward the blocked reason

- **Status:** Accepted
- **Date:** 2026-12-11
- **Spec version:** 3.30.0 (chapter 04 §8.1 to §8.3 and §11; chapter 12 `CMDD-021` and `CMDD-022`)
- **Extends:** [ADR-0330](0330-command-blocked-reason.md). Related:
  [ADR-0019](0019-localization-hooks.md),
  [ADR-0134](0134-disposed-command-wrappers-are-inert.md),
  [ADR-0269](0269-composite-command-order-and-throwing-child.md),
  [ADR-0329](0329-with-parameter-composes-a-parameterized-command.md), #616, #2552.

## 1. Context

ADR-0330 gives relay and async commands a reason beside `CanExecute`, and it
leaves the wrappers of chapter 04 §8 out of its decision. A decorated or
composite command therefore reports no reason, even when its inner commands do.
The fluent helpers of chapter 04 §9 return these wrappers, so a confirmed delete
button shows no text (#2552).

## 2. Decision

Each wrapper of chapter 04 §8 reports the reason of its inner commands. A disposed
wrapper reports null without reading them (§8.4). The rules for the others are:

1. `DecoratorCommand` and `ConfirmationDecoratorCommand` return the inner command's
   reason, or null when the inner command reports none. The extra predicate of
   `DecoratorCommand` contributes no reason.
1. `CompositeCommand` returns null while any child can execute. Otherwise it
   returns the first non-null child reason in child order (§8.1), or null when no
   child has one.

Each wrapper passes its parameter to the inner reason query as it passes it to
`CanExecute` (C# and Python, ADR-0329). The rules keep the invariant of ADR-0330: a
non-null reason makes `CanExecute` false. A decorator is blocked whenever its inner
command is, and a composite is blocked only when every child is.

A wrapper gets no reason function of its own. That would be a second source per
gate, which ADR-0330 rejected.

Decided in the readiness revision of 2026-12-03; the owner confirms or changes it
when reviewing the ADR in the pull request.

## 3. Consequences

- Additive. `CanExecute`, `Execute` and disposal of each wrapper do not change
  (`CMDD-001`..`CMDD-019`).
- A wrapper adds no notification. A consumer re-reads the reason when the
  wrapper's `CanExecuteChanged` fires, as ADR-0330 requires.
- A decorator whose own extra predicate is false is blocked with a null reason.

## 4. Rejected alternatives

- A reason function on each wrapper: a second source per gate, which ADR-0330
  rejected.
- Joining all child reasons into one string: core does not format text (ADR-0019).
