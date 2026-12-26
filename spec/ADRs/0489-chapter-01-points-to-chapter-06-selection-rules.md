# ADR 0489 — Chapter 01 points to chapter 06 for the selection rules and names two more types

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 01 §1.2 and §1.5; no normative change)
- **Related:** [ADR-0173](0173-selection-commits-without-a-membership-transaction.md),
  [ADR-0188](0188-silent-selection-refusals-for-child-select-and-destructing.md),
  [ADR-0189](0189-disposed-children-leave-current-and-container-walks.md),
  [ADR-0217](0217-disposal-refusal-first-and-catchable-swift-refusals.md), #1757.

## 1. Context

Chapter 01 §1.2 restated the `Current` contract, and two statements differed from the owning
rules in chapter 06 §3:

- Chapter 01 said that `Current = None` is legal at any time. Chapter 06 refuses it inside the
  caller's own uncommitted membership transaction.
- Chapter 01 said that the setter may dispatch with `AsyncSelection(true)`. Chapter 06 says that
  it dispatches and returns at once.

The naming table of §1.5 had no row for the read-only leaf or the modeled composite. The names of
both types differ between the flavors.

## 2. Decision

1. Chapter 01 §1.2 describes `Current` and points to chapter 06 §3, which holds the only
   statement of the selection rules.
1. The naming table and the paragraph after it name the read-only leaf and the modeled composite
   in all five flavors.

## 3. Consequences

No behavior, public API or conformance ID changes.

## 4. Rejected alternatives

- **Correct the copy in §1.2.** Two copies of the rules drift apart again.
