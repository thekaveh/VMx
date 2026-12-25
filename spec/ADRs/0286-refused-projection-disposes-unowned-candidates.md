# ADR 0286 — A refused projection disposes the candidates nobody owns

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 06 §6, `COMP-058`)
- **Clarifies:** [ADR-0224](0224-failed-population-disposes-unowned-candidates.md) Decision rule 1. Related: [ADR-0226](0226-rust-refused-population-disposes-fresh-candidates.md), #1324, #2299.

## 1. Context

ADR-0224 rule 1 says a population fails "when the reservation or ownership preflight
refuses it", and that this "covers ... the `CompositeVMOf` projection". The code disposed the
candidates only when the projector itself raised (#1324). A refusal of the projected population
before any child's construct starts (a null child, a duplicate identity, a refused membership
transaction, a refused reservation or parent transfer, or a disposal request) left the projected
children live, and each retry leaked more.

## 2. Decision

A `CompositeVMOf` population that fails before any candidate's construct starts disposes the
candidates nobody owns, with the ADR-0224 cleanup rule, in all five flavors. A failure after a
candidate's construct starts keeps today's rollback, disposes nothing, and stays retryable
(COMP-040). A null projected child fails with the flavor's null-child error. Plain `CompositeVM`
and `GroupVM` factories are unchanged, because they often return view-models the caller holds.

## 3. Consequences

- The only public-surface change is the optional TypeScript `disposeRefused` parameter on the
  protected `_attachPopulation`.
- Rust `attach_population` and its helpers gain a crate-private flag; the public API does not change.
- Existing COMP-040 retry behaviour is unchanged.
- C#, Python and TypeScript check for a null child in the shared attach step. So a null child from
  a plain `CompositeVM` factory also raises the null-child error. Plain factories still dispose
  nothing.

## 4. Rejected alternatives

- Keep the rule limited to projector failures. The projected children then leak on every
  refusal, and ADR-0224 rule 1 would stay unmet for `CompositeVMOf`.
- Dispose on every attach failure. It breaks COMP-040 retry, because a failure after a construct
  starts would then destroy children the caller retries with.
- Cover plain `CompositeVM` and `GroupVM` factories. They return caller-held children.
