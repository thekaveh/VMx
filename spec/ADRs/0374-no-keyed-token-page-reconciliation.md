# ADR 0374 — No keyed reconciliation for token pages; fetch functions skip loaded keys

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0261](0261-token-pager-construct-failure.md), [ADR-0273](0273-token-paged-items-are-caller-owned.md), [ADR-0301](0301-token-pager-cleanup-item.md), #390, #323, #1627, #2282.

## 1. Context

Spec chapter 21 §6.2 says a load appends the page it fetched, and a refresh keeps the accumulator
only when the new first page matches the old head. VMx neither refetches nor reconciles later
pages, and a stale operation must return without mutating state. `TokenPagedComposition` has three
options: `autoConstructOnAdd`, `pagesEqual` and `cleanupItem`. The issue asked for an optional keyed
policy or a recorded rejection.

## 2. Decision

1. VMx ships no key selector, merge policy or reconciliation option on `TokenPagedComposition`. Spec
   21 §6.2 stays as it is: a load appends, a refresh keeps the accumulator only on a head match, and
   VMx neither refetches nor reconciles later pages.
1. An application whose backend repeats records skips loaded keys in its fetch function, before it
   creates view-models. The first copy wins; a refresh shows edits.
1. A view-model is created only for a kept model. The caller owns the items (ADR-0273). A caller that
   passes `cleanupItem` receives each item that a replaced accumulator releases (ADR-0301).
1. Each load reads the keys of the current items. No key history is kept.
1. The checked TypeScript recipe in `builders-collections-tree-utilities.md` §6.7.12 shows rules 2 to
   4\. Every flavor applies them in its fetch function.

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- `builders-collections-tree-utilities.md` gains §6.7.12, and the five sections after it move up one
  number.

## 4. Rejected alternatives

- **A keyed reconciliation option in five flavors.** It needs rules for in-place replacement,
  deletion, reordering and the disposal of replaced view-models, plus conformance IDs, with no
  consumer asking. The stale-operation rule of spec 21 §6.2 would also have to cover merges.
- **Updating existing view-models in place from a later page.** It changes item identity mid-list,
  and each replaced view-model needs its own release.
- **Default deduplication by item equality.** Each page builds new view-model objects, so reference
  equality never matches.
