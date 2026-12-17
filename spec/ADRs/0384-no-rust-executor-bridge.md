# ADR 0384 — No Rust executor bridge; the Dispatcher and Scheduler traits are the seams

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0103](0103-rust-owned-hot-stream-facade.md), [ADR-0106](0106-rust-executor-neutral-interactions.md), [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md), #401, #67, #323.

## 1. Context

The Rust crate starts library threads in four places: `DefaultDispatcher` (`vmx-foreground` and
`vmx-background`), `SystemScheduler` (`vmx-timer`), per-run workers of the async command and resource
types, and one thread on a panic path. The workers are unnamed `std::thread` spawns, and
`AsyncRelayCommand::execute_async` returns a `JoinHandle` by API, so the core owns those threads. The
crate depends only on `serde` and `thiserror` and keeps MSRV 1.88. Both Rust examples build their
view-models with `NullDispatcher`, and an issue search finds no tokio or async-std user. The issue asked
whether VMx should ship an optional bridge to a consumer's async executor.

## 2. Decision

1. VMx ships no executor bridge: no companion crate, no Cargo feature, and no dependency on tokio,
   async-std, smol or any other runtime. The crate keeps `serde` and `thiserror` as its only dependencies
   and MSRV 1.88.
1. An application with its own executor uses the existing public seams: a `Dispatcher` (`NullDispatcher`,
   `ImmediateDispatcher`, `ManualDispatcher` drained from the host loop, or its own `Dispatcher` type) and
   a `Scheduler` passed through `with_scheduler` or `DelayedTask::new`.
1. The per-run worker threads of `AsyncRelayCommand`, `ConfirmationDecoratorCommand` and
   `AsyncResourceVm` stay as they are and are documented as a known limit. No seam moves them onto a
   consumer executor. The same applies to the thread that resumes a waiting child walk while a panic
   unwinds.
1. The question reopens when a named consumer on a specific executor reports a measured cost of those
   per-run workers (thread count, latency or a runtime conflict). The fix then is an injected spawner in
   the core (its own ADR), not a bridge crate.

## 3. Consequences

- No code, manifest, API baseline or CI change.
- The Rust page gains §7.6.3.1, a table of each thread with the seam that avoids it, or a known limit.

## 4. Rejected alternatives

- **A tokio bridge feature.** It picks an executor without a consumer, adds an optional dependency and
  MSRV coupling, and leaves the per-run threads in place.
- **A companion crate per executor.** The same, multiplied by each executor, with its own release
  channel.
- **Route the per-run workers through `Dispatcher` now.** It is a core change to three types with no
  measured cost; rule 4 names the evidence that would justify it.
