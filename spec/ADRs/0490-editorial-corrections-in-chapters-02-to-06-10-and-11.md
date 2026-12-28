# ADR 0490 — Editorial corrections in chapters 02 to 06, 10 and 11, and no more VMX-NNN citations

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapters 02 to 06, 10 and 11; no normative change)
- **Related:** [ADR-0047](0047-v3-lifecycle-threading-semantics.md),
  [ADR-0148](0148-spec-prose-corrections-maintenance.md),
  [ADR-0223](0223-local-only-raise-is-inert-after-disposal.md), #1758.

## 1. Context

- Two section references named the wrong section: chapter 05 §2.3 for hub transactions, and
  chapter 02 §2.4 for background work.
- Three examples named members that no flavor ships: `vm.Status.Where(...)`, a composite's
  current-changed stream, and `model_hinter`.
- Three statements omitted facts that other chapters state: the names of the local-only raise
  primitive and its absence in Rust, the parent-supports-selection condition of `can_select()`,
  and that Rust ships none of the helpers of chapter 03 §7.1 to §7.3 and §7.5.
- Seven chapters cited `VMX-NNN` IDs. Only an archived audit report defines them.

## 2. Decision

1. The references, examples and statements above are corrected.
1. A chapter cites the ADR that records a decision, not a `VMX-NNN` ID. A tag with no ADR, or
   next to a citation of its ADR, is dropped.

## 3. Consequences

- No behavior, public API or conformance ID changes.
- ADRs and library comments keep their `VMX-NNN` tags as history.

## 4. Rejected alternatives

- **Define the `VMX-NNN` scheme in chapter 00 §5.** The normative text would then depend on an
  archived report.
