# ADR 0396 — The modeled setter publishes ModeledHint when the committed hint differs from the last published hint

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 05 §3, rule 3; chapter 12 `CVM-013`; no conformance ID changes)
- **Amends:** [ADR-0282](0282-modeled-setter-commits-model-and-hint-together.md) rule 4.
- **Related:** [ADR-0282](0282-modeled-setter-commits-model-and-hint-together.md), #2737, #2766 (moves the `CVM-013` entry to chapter 12 §7).

## 1. Context

ADR-0282 rule 4 publishes `"ModeledHint"` when the new hint differs from the previous hint. A nested assignment
can make that comparison miss a change. A modeled leaf holds `(title, body)` and its hinter returns the title.
Assigning `("b", "y ")` from `("a", "x")` commits hint `"b"` and publishes `"Model"`. A `"Model"` observer then
assigns `("b", "y")`, which has the same hint `"b"`. The nested call compares `"b"` with the committed `"b"`,
publishes nothing, and the outer call stops on the generation check. The hint went from `"a"` to `"b"`, and no
`"ModeledHint"` message was sent, so a view bound only to the hint keeps the old value. Every flavor compared
with the committed hint. The `CVM-013` nested case used a distinct hint for each model, so it did not catch this.

## 2. Decision

Owner decision, 2026-12-13: compare with the last published hint.

Rule 4 of ADR-0282 is amended. After the `"Model"` notification, and only if the generation is unchanged, the
setter publishes `"ModeledHint"` when the committed hint differs from the last hint published, and then calls
`OnModelChanged`. A new leaf's last published hint is its initial hint. A nested assignment that keeps the
committed hint publishes it once.

Rejected:

- Keeping ADR-0282 as written: a view that binds only `ModeledHint` can show a stale hint until the next change.

## 3. Consequences

- Chapter 05 §3 rule 3 and the `CVM-013` entry describe the new comparison. `CVM-013` gains a case, and no
  conformance ID is added.
- Every flavor keeps one private field for the last published hint.
- Rust records the initial hint at the first assignment instead of in the builder. A hinter call at
  configuration time would run user code before the component exists, and the hinter count would change.
- The public API does not change.
