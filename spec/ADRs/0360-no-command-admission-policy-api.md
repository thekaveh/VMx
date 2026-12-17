# ADR 0360 — Async commands get no admission-policy API

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0056](0056-v3-async-command-cancellation.md),
  [ADR-0100](0100-async-resource-vm.md),
  [ADR-0143](0143-formvm-single-flight-approval.md),
  [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md),
  [ADR-0302](0302-async-resource-refresh-and-ensure-loaded.md), #376, #593, #1595, #1617,
  #1618, #323.

## 1. Context

`AsyncRelayCommand` drops a start while a run is in flight (spec 04 §10.2). The issue asked
whether VMx should add other admission policies: a first-in-first-out (FIFO) queue, supersede
(cancel the running run and start again at once), queue-latest (run once more after the
current run), and bounded parallelism.

A persistence command needs the drop rule, because approval is an external effect. A search
needs no async admission, because `SearchableState` filters after a debounce. Results that
must show the newest input already restart through `AsyncResourceVM`: each admitted start
cancels the previous loader, and a stale result cannot publish (spec 23 §6). Queue-latest is
a recipe of about ten lines on today's command, because every flavor clears the in-flight
state before it sends the completion notification.

## 2. Decision

1. `AsyncRelayCommand` keeps drop as its only admission rule in all five flavors.
1. Work whose result is shown restarts through `AsyncResourceVM.refresh()` (spec 23 §4).
1. "Run once more after the current run" is a documented recipe: one command and a flag. The
   run clears the flag before it reads its input, and a completion-notification handler starts
   one more run when the flag is set.
1. Effects keep drop. A cancellation cannot undo an effect that the running call already
   committed, so a restarted effect is not offered.
1. No FIFO queue and no bounded parallelism. Independent items use one command each.

The docs page `command-families.md` shows the recipes with checked TypeScript snippets, and
`langs/typescript/tests/unit/commandAdmissionRecipes.test.ts` pins them together with the drop
rule.

## 3. Consequences

- No API, no conformance ID, and no flavor change. `CMD-012`, `CMD-019`, `DISP-002` and
  `ARES-008` stay as they are.
- The phase-4 forecast "#376 admission with restart" in the upstream-candidates plan is
  withdrawn. The plan's guidance already sends a consumer to `reloadCommand`.
- The decision is reopened only when a public consumer shows a need that the two recipes do
  not meet.

## 4. Rejected alternatives

- **An opt-in `supersede` (restart) builder flag.** Two runs of one command overlap; results
  already restart in `AsyncResourceVM`; and a restarted effect cannot undo what the cancelled
  run committed.
- **A `queueLatest` mode, or a `withExecutionPolicy(...)` wrapper.** The recipe covers the one
  consumer, and a wrapper is a new public type in five flavors.
- **A bounded FIFO queue with capacity and overflow outcomes.** No consumer.
- **Bounded parallelism.** No consumer. Independent items use one command per item.
- **Per-parameter admission (`isExecutingFor(parameter)`, #593).** No flavor has a parameterized
  async command; #1595 owns that question.
- **A restart policy on `AsyncResourceVM.reloadCommand`.** `reload()` already supersedes, and a
  second rule would change `ARES-001` and `ARES-008`.
