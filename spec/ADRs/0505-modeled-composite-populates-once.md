# ADR 0505 — A modeled composite calls `ChildrenModels` once per committed population

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 06 §6; `COMP-071`)
- **Clarifies:** [ADR-0204](0204-rust-container-builders-and-members.md) Decision rule 1. Related:
  [ADR-0122](0122-defer-container-disposal-through-membership-transactions.md),
  [ADR-0286](0286-refused-projection-disposes-unowned-candidates.md), #1896.

## 1. Context

Chapter 06 §1 says that a composite evaluates its children factory once, for the non-modeled
composite only. §6 said that the modeled composite evaluates `ChildrenModels()` on `construct()`,
which reads like every construct. ADR-0204 stated the rule for the Rust `CompositeVm` and
`GroupVm`, and left `ModeledCompositeVm` out. All five flavors call `ChildrenModels` until one
population commits, and never after. `COMP-007` checks one construct only.

## 2. Decision

1. The rule covers the modeled composite in every flavor. A later `construct()` or
   `reconstruct()` keeps the children. A failed population attaches nothing, so the next
   `construct()` calls the factory again.
1. `COMP-071` checks one factory call and the same child instances, for both composites.

## 3. Consequences

No behavior or public API changes. Each flavor gets one conformance test.

## 4. Rejected alternatives

- **Change only the docs page.** The spec is the source of truth, and the gap was in §6.
- **Add an operation that reads the models again.** That is a new feature.
