# ADR 0352 — A bounded differential-trace pilot for lifecycle and serviced collections

- **Status:** Accepted
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (decision record; tooling only; no spec chapter or catalog change)
- **Related:** [ADR-0053](0053-swift-converge-illegal-transition-and-non-child-current-to-throw.md),
  [ADR-0096](0096-serviced-collection-parity.md),
  [ADR-0120](0120-rust-id-based-message-senders.md), #368, #323, #345.

## 1. Context

Every conformance case is hand-written. Ordering, reentrancy and cleanup bugs appear in
sequences that no single case covers. Two domains have written expected results: the
20-row `spec/fixtures/lifecycle-transitions.json`, with spec 02 §2.5 (rollback) and §4
(no-ops), and serviced collections, with spec 21 §2.3 and ADR-0096 (bounds, no-ops and
divergences). A pilot can measure whether random sequences find real defects before
more runners are built.

## 2. Decision

Build a bounded, tooling-only pilot over two domains: lifecycle transitions and
`ServicedObservableCollection` mutations. Python and TypeScript run it; C#, Swift and
Rust do not. Traces are data, and no package or spec changes.

1. **Generator.** A VMx-owned SplitMix64 generator, with no property-based testing library.
   The oracle never decides an outcome the spec does not state.
1. **Oracle.** Lifecycle rows come from the fixture. Collection semantics follow spec 21
   and ADR-0096: bounds errors leave the list unchanged; `remove` of an absent item is
   `missing`; `move` is strict.
1. **Normalization.** Each flavor's raw outcome maps to the oracle's class. Anything
   unlisted is a mismatch.

| Domain     | Flavor     | Raw                     | Class                | Cite                                           |
| ---------- | ---------- | ----------------------- | -------------------- | ---------------------------------------------- |
| lifecycle  | both       | `StatusTransitionError` | `illegal_transition` | `spec/fixtures/lifecycle-transitions.json`     |
| lifecycle  | both       | `HookFailure`           | `hook_failure`       | `spec/02-lifecycle.md`                         |
| collection | python     | `IndexError`            | `bounds`             | `spec/ADRs/0096-serviced-collection-parity.md` |
| collection | typescript | `RangeError`            | `bounds`             | `spec/ADRs/0096-serviced-collection-parity.md` |
| collection | python     | `ValueError`            | `missing`            | `spec/ADRs/0096-serviced-collection-parity.md` |
| collection | typescript | `return:false`          | `missing`            | `spec/ADRs/0096-serviced-collection-parity.md` |

**Why:**

- Both domains state their expected results in the spec, so each generated step has a
  checkable answer.
- Python and TypeScript run in one Linux job, with setup that CI already uses. Swift has
  no Linux CI (`AGENTS.md` §1).
- SplitMix64 is ten lines and adds no dependency. Python's `random` keeps only its
  `random()` sequence stable across versions.
- Traces are data, not generated code, and ship in no package, so the code-generation
  gate (`docs/content/specification-conformance.md` §10.5.3) does not apply.

**Rejected:**

- **All five flavors now.** Three more runners before any evidence of value.
- **Hypothesis and fast-check.** Two new dependencies that cannot share one seed or trace format.
- **New conformance IDs or spec text.** The pilot checks existing rules only.
- **A required CI check.** The job stays advisory while the pilot is judged.

## 3. Consequences

Evaluation with seed 1, 1,000 traces per domain, up to 40 steps per trace (`pilot --seed 1 --count 1000`):

- **Traces:** 2,000 (1,000 per domain). **Steps:** 40,774. **Seconds:** 0.98.
- **Mismatches:** 0 unknown. The pilot found no library defect, so `known.json` is empty
  and no pilot finding is recorded.
- **Divergences (expected, both normalize to one class):** `IndexError` and `RangeError`
  as `bounds`, 5,760 steps; `ValueError` and `return:false` as `missing`, 2,365 steps.

The advisory `differential` job runs 200 traces per domain, within a 120-second budget,
on every push and pull request to the conformance workflow's triggers.

## 4. Rejected alternatives

The alternatives are listed under Decision. The pilot also does not check commands, async
operations or cancellation, which would need their own domains and an ADR.

## 5. Stop rule

C#, Swift and Rust runners and a third domain are added only after a pilot mismatch leads
to a fixed library defect. If no pilot mismatch leads to a fix within 90 days of this ADR's
date, one pull request removes the `differential` job, `tools/differential-pilot.py` and
`tools/differential/`, and this ADR stays as the record.
