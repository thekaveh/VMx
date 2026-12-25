# ADR 0388 — XState workflows are a TypeScript recipe, not a package

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md), #405, #323, #2498, #2507.

## 1. Context

- The need is the boundary: ownership, one clock, lifecycle apart from workflow. Three recipe tests prove it (Evidence).
- The adapter is about 60 lines over `ComponentVMOf` and `RelayCommand`.
- XState 5 takes a `clock` with `setTimeout` and `clearTimeout` (RTS study comment of 2026-12-03). Built over the scheduler, it keeps one clock per view-model (ADR-0219).
- Games keep workflows in the simulation (same comment); flat timers are #2507's scope.

> **Note (corrections since this ADR).** This ADR has no Evidence section. The three recipe
> tests are in `examples/typescript/integration-recipes/tests/xstate.test.ts`.

## 2. Decision

1. No statechart package; no published VMx package depends on XState. The recipe lives in the private example `examples/typescript/integration-recipes`, which pins `xstate` exactly.
1. Workflow state is the model of a component view-model. Workflow events never change the lifecycle.
1. An owned actor starts at construct and stops at dispose. A borrowed actor is never started or stopped by the view-model. Destruct unsubscribes; construct shows the current snapshot, then subscribes.
1. An owned actor's `clock` runs on the view-model's injected scheduler (spec 11 §6; one clock, ADR-0219). A borrowed actor uses its owner's clock.
1. Flat timed states use `DiscriminatorVM` and `DelayedTask` (or #2507, if accepted). XState is for nested or parallel states, history and invoked services.
1. Supported engine: the example's exact `xstate` 5 pin, updated by Dependabot and run by CI.

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- The example gains the exact `xstate` pin and three files; the docs gain page 9.15.

## 4. Rejected alternatives

- A published adapter package: a peer range, release pipeline and API baseline for about 60 lines; no consumer asked.
- No-go: the lifecycle and workflow confusion stays undocumented, while a recipe costs three files.
- Adapters for other flavors' statechart engines: no consumer.
- Mapping workflow states onto the lifecycle status: one status would carry two meanings.
