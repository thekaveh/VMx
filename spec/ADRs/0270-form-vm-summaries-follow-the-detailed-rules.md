# ADR 0270 — FormVM summaries state the approval, validation and disposal rules of §5.1 to §5.5

- **Status:** Accepted
- **Date:** 2026-12-05
- **Spec version:** 3.30.0 (chapter 20 §1, §2, §4 to §6, §8.2, §9 and §10; chapter 12 `FORM-014`)
- **Related:** [ADR-0038](0038-spec-accuracy-corrections-and-form-014.md), [ADR-0087](0087-formvm-reset-on-approved.md), [ADR-0143](0143-formvm-single-flight-approval.md), [ADR-0144](0144-formvm-failure-atomic-model-updates.md), [ADR-0174](0174-formvm-queues-updates-during-approval-publication.md), #1771.

## 1. Context

Chapter 20 states the `FormVM` approval, validation and disposal rules twice: as
summaries (§1, §2, §4, §5, §6, §8.2, §9 and §10) and in detail (§5.1 to §5.5). Several
summaries contradicted the detailed rules:

- §1 and §2 disagreed on whether every flavor has an injectable equality function, and
  the §4 list had no Rust entry.
- §1 and §9 gave `CanExecute` formulas without the in-flight gate of §5.3.
- §5 omitted two validation triggers: the reset commit and the deny preparation.
- §6 drew a diagram without the default-mode and raced-persist transitions.
- §8.2 said that `ApproveErrors` carried only persister failures.
- §10 said that `Dispose()` completes the approval observables but not `ErrorsChanged`.

## 2. Decision

Each summary restates its detailed rule and points to it. Where a summary contradicted
the detail, the detail governs. `FORM-014` pins the completion of `ErrorsChanged` at
`Dispose()`, which the summaries now state.

## 3. Consequences

- No behavior or API change. Every flavor already meets the new `FORM-014` clause.
- A later summary edit that contradicts §5.1 to §5.5 is a spec defect to fix, not a new rule.

## 4. Rejected alternatives

- Delete the summaries. §1 is the chapter overview, so readers meet it first.
- Leave the summaries as they are. A reader meets them before the detail.
