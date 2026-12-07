# ADR 0291 — Strict mode gates the Save command only

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 20 §5 and §9, `FORM-009`)
- **Clarifies:** [ADR-0030](0030-form-vm.md) (strict mode). Related: [ADR-0071](0071-form-validation.md), [ADR-0143](0143-formvm-single-flight-approval.md), #1803.

## 1. Context

Chapter 20 §9 said that strict mode "Prevents saving an unchanged form". In every flavor, strict mode
gates only `ApproveCommand.CanExecute()`: a direct awaitable approve on a valid, unchanged strict form
is admitted and calls the persister. ADR-0030 defines strict mode as a `CanExecute` rule, ADR-0071 gates
approval on validity regardless of strict mode, and the form guide states that a strict, valid, clean
form may still be persisted explicitly.

## 2. Decision

Strict mode gates the Save command only: `ApproveCommand.CanExecute()` is `false` while the form is
invalid or clean. The awaitable approve (`ApproveAsync()`, `approve_async()`, `approveAsync()`) is not
gated by strict mode. On a valid, clean strict form it is admitted under chapter 20 §5.3 and calls the
persister once. This ADR clarifies ADR-0030.

**Why:** the command predicate is the only strict-mode check in every flavor, and the §5.3 admission
conditions (disposal, validity and no approval in flight) are the same in all five flavors. Only the §9
bullet disagrees, so the spec is the defect. Default mode keeps "re-saving without a change" for the
command, and a direct call is the same escape hatch in strict mode.

## 3. Consequences

- No library code changes. `FORM-009` gains a clause, and each flavor's tests pin the awaitable path.
- Chapter 20 §5 and §9 state the rule.

## 4. Rejected alternatives

- Make the awaitable approve a no-op while strict and clean. It changes admission in five flavors and the
  strict `FORM-033` cases, contradicts ADR-0030, ADR-0071 and the guide, and breaks callers that persist
  explicitly.
- Leave §9 as it is. The spec would keep a rule that no flavor implements.
