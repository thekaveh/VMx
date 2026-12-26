# ADR 0502 — Chapter 23 names the threads of the Rust `AsyncResourceVm`

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 23 §10; no normative change)
- **Clarifies:** [ADR-0140](0140-rust-worker-threads-for-admitted-work.md). Related:
  [ADR-0133](0133-python-async-resource-operation-loop-ownership.md),
  [ADR-0195](0195-command-continuation-timing-order-and-thread.md),
  [ADR-0302](0302-async-resource-refresh-and-ensure-loaded.md),
  [ADR-0303](0303-async-resource-reset-intent.md), #1779.

## 1. Context

Chapter 23 §10 said that transitions run on the host async continuation context, and that the
primitive does not dispatch loader work. The loader table in §3 says that a Rust loader runs on a
VMx thread, and ADR-0140 gives each Rust load a waiting worker and a loader worker. §10 had no
Rust paragraph.

## 2. Decision

1. The two general sentences of §10 cover C#, Python, TypeScript and Swift.
1. A Rust paragraph names the thread of each `state` publication: the waiting worker for
   `Loading` and for a cancelled command, the loader worker for the settled state, and the
   calling thread for `cancel()` and `reset()`.
1. VMx does not marshal these notifications to a dispatcher.

## 3. Consequences

No behavior, public API or conformance ID changes. No conformance ID checks a publishing thread,
because the thread differs between the flavors.

## 4. Rejected alternatives

- **Publish `state` through the foreground dispatcher in Rust.** That is a behavior change.
