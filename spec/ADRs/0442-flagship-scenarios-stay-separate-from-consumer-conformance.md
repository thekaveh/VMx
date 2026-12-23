# ADR 0442 — Flagship scenarios stay separate from consumer conformance

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Clarifies:** [ADR-0102](0102-consumer-conformance-adapter-schema.md) §2.4 (the
  in-repository flagships are not independent consumers)
- **Related:** [ADR-0243](0243-fixture-json-schemas-and-consumer-case-id-rule.md), #1717.

## 1. Context

VMx has two JSON formats for step-by-step checks of application view-models:

- **The flagship scenario format.** Two files in `examples/` describe one Notes workspace
  lifecycle and one theme scenario. Each of the four Notes Showcases runs them with its own
  executor, and `tools/check-showcase-parity.py` checks their structure. The format has no
  schema.
- **The consumer-conformance v1 format** (ADR-0102). It has a schema,
  `spec/schemas/consumer-conformance-v1.schema.json`, and a TypeScript runner.

Neither format defines a conformance ID. #1717 asked whether the flagships should move to the
v1 schema, and whether they then count as consumers for the gate of ADR-0102 §2.4.

A move saves little. Only TypeScript has a v1 runner, so the C#, Python and Swift executors
stay hand-written. The four executors have 1,023 lines, and the TypeScript one has 257. A
move also needs workarounds in the adapter:

- v1 has no step for an operation that must be rejected. The Notes scenario has one.
- v1 messages are JSON objects. The Notes scenario lists its events as strings.
- A v1 step checks one path. A flagship step compares a whole snapshot, so it becomes several
  steps or one comparison of the root.

## 2. Decision

1. The flagship scenario format stays separate and internal to the examples. The flagships do
   not move to the v1 schema, and no v2 schema is added for them.
1. The flagships in this repository are not independent consumers for condition 1 of ADR-0102
   §2.4. The VMx maintainers write them against the VMx source, so counting them would let
   the project satisfy its own gate.

## 3. Consequences

- The scenario files, the four executors, the parity check, the v1 schema and its runner do
  not change.
- A later move of the flagships needs a new ADR.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **Move the flagships to v1, with the workarounds in the adapters.** It saves one executor
  and gives no evidence for the gate.
- **Add a v2 schema with steps for a rejection and a partial snapshot.** It adds public
  schema surface for a format that only the examples need.
- **A React pilot as evidence only.** It cannot count for the gate, so it adds a test without
  a use.
