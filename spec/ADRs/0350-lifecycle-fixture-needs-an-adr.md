# ADR 0350 — A change to the lifecycle transition table needs an ADR

- **Status:** Accepted
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (no chapter change; the spec version does not move)
- **Related:** #1787, #1786, [`spec/02-lifecycle.md`](../02-lifecycle.md) §8.

## 1. Context

The ADR rule (CONTRIBUTING §3) exempts every file under `spec/fixtures/`.
`spec/fixtures/lifecycle-transitions.json` is more than a test input. Chapter 02
§8 delegates the complete transition matrix to it, and the C#, Python,
TypeScript and Swift runtimes decide lifecycle legality from it. A pull request
could therefore change lifecycle legality without a decision record. Rust does
not read the table at run time. It hard-codes the same legality in `match` arms,
and the `LIFE-011` test checks the two against each other.

The other three fixtures (`command-truthtable.json`, `message-ordering.json` and
`derived-properties.json`) are conformance-test inputs and do not drive runtime
behavior.

## 2. Decision

A change to `spec/fixtures/lifecycle-transitions.json` needs a new ADR in the
same pull request, or the `no-adr-needed` label, as a chapter change does. The
other three fixtures stay exempt. `tools/check-spec-adr.py` enforces this through
`ADR_REQUIRED_SPEC_FILES`.

## 3. Consequences

- A fixture-only change to lifecycle legality records its decision in
  `spec/ADRs/`.
- No chapter, conformance ID or flavor changes. Each runtime's copy of the table
  stays byte-identical to the spec fixture, as `tools/check-fixture-sync.py`
  enforces.
- The `no-adr-needed` label still bypasses the rule for a typo-only edit.

## 4. Rejected alternatives

- Remove the whole `spec/fixtures/` exemption. The other three fixtures are test
  inputs, and an ADR for each would add noise without a decision.
- Add a checker that compares chapter 02 prose with the table. That would be a
  second copy of the matrix.
