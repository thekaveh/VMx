# ADR 0508 — Spec chapters state current rules without release tags or history

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapters 01 to 11 and 13 to 21; no conformance ID)
- **Related:** [ADR-0149](0149-spec-prose-corrections-chapters-02-23.md),
  [ADR-0174](0174-formvm-queues-updates-during-approval-publication.md),
  [ADR-0176](0176-form-publication-waits-join-the-wait-for-graph.md),
  [ADR-0180](0180-nested-formvm-updates-notify-at-the-outermost-update.md), #1763.

## 1. Context

The chapters mixed current rules with release tags, history clauses, closed issue numbers as rule
sources, and one note without a label. `spec/HISTORY.md` and the ADRs hold the history. A tag also
made the quote `§"Search / filter"` of chapter 07 §6 miss its target.

## 2. Decision

1. A heading and a rule carry no release tag. An ADR citation in the same parentheses stays.
1. Rule text states the current behavior. Each history clause is deleted, and the ADR that it
   names stays cited.
1. Chapter 20 cites ADR-0174, ADR-0180 and ADR-0176 in place of two closed issues.
1. Chapter 02 §6.1 links its open question to the ledger of open cross-flavor decisions.
1. A note that describes flavor behavior and states no rule starts with
   `**Implementation note (informative):**`, as the note in chapter 11 §4 does.

## 3. Consequences

- No behavior, public API or conformance ID changes, and no section number changes.
- Chapter 12 keeps its headings, because tools read them.
