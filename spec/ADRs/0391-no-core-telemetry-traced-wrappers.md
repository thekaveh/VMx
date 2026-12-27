# ADR 0391 — No core telemetry; applications trace loaders and command tasks with wrappers

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0199](0199-async-resource-loader-cancellation-restores-the-stable-state.md), #408, #323, #96, #407.

## 1. Context

- Every async operation in VMx runs application code that the application passes in: the `loader` of `AsyncResourceVM` (`langs/typescript/src/state/asyncResourceVM.ts:40`) and the task of an `AsyncRelayCommand`. A wrapper there sees the start, the end, the signal and the error, with no hook inside VMx.
- The recipe's test passed at `38e86db7` (scratch worktree): five calls give `metrics.load:ok`, `metrics.load:error`, `metrics.load:cancelled`, `metrics.refresh:ok` and a nested `metrics.load:ok`, each ended once.
- Classification needs no new rules: spec 23 §7 already defines the native cancellation signal and maps timeout errors to `Error` (`spec/23-async-resource-vm.md:179-201`).
- Hub messages do not mark the start and end of work, so DevTools cannot derive durations (`langs/typescript/src/devtools/types.ts:13`, `:19`: `sequence`, `timestamp`).
- Real tracers (OpenTelemetry and others) keep their own context and exporters; a VMx schema would sit between the app and its tracer.

> **Note (corrections since this ADR).** The `loader` option is the `loader` member of
> `AsyncResourceVMOptions` in `asyncResourceVM.ts`; line 40 was stale at merge. The native
> cancellation signals and the timeout rule are in spec chapter 23 §7; lines 179 to 201 did
> not include the timeout rule.

## 2. Decision

1. VMx adds no telemetry schema, operation events, tracing hooks or exporter in any flavor, and no VMx package depends on a tracing library. DevTools events stay as shipped.
1. An application traces the work it hands to VMx: it wraps the loader of an `AsyncResourceVM` or the task of an async command. The wrapper starts a span at the call and ends it exactly once.
1. The outcome follows spec 23 §7: the native cancellation signal, or a call that ends after its signal aborted, is `cancelled`; any other failure, timeouts included, is `error`; otherwise `ok`.
1. Causality comes from the tracer's own context; wrappers that call each other nest their spans.
1. Names, fields, redaction and sampling belong to the application; VMx passes no model to the wrapper.
1. The checked TypeScript recipe in `typescript.md` §7.4.8.1 shows rules 2 to 4; other flavors wrap their loaders and command tasks the same way.

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- The TypeScript guide gains §7.4.8.1.
- This issue no longer waits on #96.

## 4. Rejected alternatives

- A versioned operation schema (`operationStarted`, `operationFinished`) with hooks in every command, resource and form in five flavors: new API, conformance IDs and benchmarks for what a wrapper at the call site already gives.
- An OpenTelemetry dependency or exporter in a VMx package: a third-party runtime dependency.
- Durations and causality on DevTools events: the bridge observes hub messages, and hub messages do not mark the start and end of work.
