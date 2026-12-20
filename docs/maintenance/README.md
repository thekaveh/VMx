# Maintenance records

This directory holds maintainer records. They are not product documentation.
Use the specification, ADRs, and the documentation site for normative or
operational guidance.

## 1. Live ledgers

Maintainers keep these files current.

- [Maintenance contract ledger](2026-07-01-contract-ledger.md): external
  package, tool, CI, and publication contracts. `tools/check-workflow-pins.py`
  reads its action-pin inventory.
- [Rust parity status](2026-07-16-rust-capability-parity.md): Rust member
  evidence, the recorded difference in §12.7 and the closed item in §12.14. The
  Rust flavor page summarizes the current items; the site does not publish this
  ledger.
- [Open cross-flavor decisions](2026-10-18-open-cross-flavor-decisions.md):
  known flavor differences and spec gaps that wait for an owner decision.
- [Application starters](2026-10-27-application-starters.md): starter
  decision, stop condition, pilot evidence, delivery path and remaining
  channels (issue 410; issues 1037, 1038 and 1719).
- [Dependency lock regeneration](2026-11-09-dependency-lock-regeneration.md):
  the regeneration command of each lock file and the CI check that names it.

## 2. Historical records

These files record point-in-time work. Their paths, versions, and conclusions
can be out of date.

- [Swift NotesShowcase test deadlock](2026-07-16-swift-notesshowcase-test-deadlock.md):
  resolved 2026-07-22.
- [React consumer pilots](2026-08-10-vmx-react-consumer-pilots.md): adapter
  migration pilots for issue 80.
- [TypeScript DevTools DayDreams pilot](2026-08-11-typescript-devtools-daydreams-pilot.md):
  DevTools validation for issue 96.
- [TypeScript testing utilities pilots](2026-08-11-typescript-testing-utilities-pilots.md):
  testing-utility validation for issue 84.
- [Concurrency test audit](2026-09-24-controlled-interleavings-audit.md):
  controlled-interleaving work for issue 348.
- [Rust ownership-test evidence](2026-11-10-rust-ownership-test-evidence.md):
  test-internal evidence and limits for the Rust serviced-collection ownership
  tests (`COL-055` and `COL-062`).
- [Form model lens pilot](2026-10-27-form-model-lens-pilot.md): lens
  feasibility for issue 411; recommends no public lens.
