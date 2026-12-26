# ADR 0506 — Chapter 10 names the types without a builder and every required field

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 10; `BLD-002` and `BLD-006`; no normative change)
- **Clarifies:** [ADR-0035](0035-builder-audit-followthrough.md),
  [ADR-0055](0055-v3-positional-options-construction.md) §2.2. Related:
  [ADR-0325](0325-construction-option-vocabulary.md),
  [ADR-0327](0327-parallel-construction-path-dispositions.md), #1588.

## 1. Context

Chapter 10 did not match the builders of the five flavors:

- The opening said that every VM and command has a builder, except the types that their chapters
  name as constructor-only. It named one such type, and twelve more have no builder.
- The table of required fields left out the child mapper of the modeled composite, the VM factory
  of `HierarchicalVM`, and `AsyncRelayCommand`, which requires no field.
- §4 left out seven defaults that the family chapters state.
- §7 called the builder the only form for VMs that have public constructors (ADR-0325, ADR-0327).
- `BLD-002` and `BLD-006` did not name the Rust error.

## 2. Decision

1. The opening names the types with a builder and the types without one.
1. §3 and §4 list the missing fields and defaults.
1. §7 says that the less-common VMs have no options form, and names the public constructors as a
   supported path.
1. The two catalog entries name the Rust result.

## 3. Consequences

No behavior, public API, test or conformance ID changes.
