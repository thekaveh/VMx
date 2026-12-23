# ADR 0440 — Rust streams get no time operators; a `DelayedTask` samples them

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0002](0002-rx-as-reactive-primitive.md),
  [ADR-0103](0103-rust-owned-hot-stream-facade.md),
  [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md),
  [ADR-0309](0309-change-set-keyed-coalescing.md), #1658, #1711.

## 1. Context

A live series, such as a training loss, can gain thousands of points a second. A view of it
draws at most once per interval. C#, Python, TypeScript and Swift take the operator for this
from their reactive library (ADR-0002). Rust has VMx-owned streams (ADR-0103), and these have
no time operator. #1711 asked whether to add a sampling method to them.

A Rust sampler is a few lines on shipped API. In the checked recipe, 10,000 points arrive in
100 batches on a virtual clock. The view draws 10 times, 100 ms apart. The last draw has 500
buckets and keeps the global minimum and maximum. ADR-0309 already rejected a latest-value
sampler and named `DelayedTask` as the pulse.

## 2. Decision

1. VMx adds no sampling, throttling or debouncing method to the Rust `ValueStream` or
   `EventStream`.
1. A Rust view samples a stream with one `DelayedTask`. On each value, it schedules the draw
   only when `is_pending()` is false. A second `schedule` restarts the delay (`DLY-002`), so
   a sampler without this check never draws while values keep arriving.
1. The draw reads the current state when it runs. The sampler stores no value.
1. The section "High-Rate Series" of the state helpers page shows this rule in a checked
   recipe.
1. Reopen this decision when a Rust consumer needs a time operator that this recipe cannot
   express.

## 3. Consequences

- The docs gain one section with a TypeScript and a Rust recipe, and a table that names the
  operator of each flavor.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **A `sampled(scheduler, interval)` method on the Rust streams.** It adds a public API to
  one flavor for a few lines of recipe code.
- **A Rust reactive crate.** ADR-0103 removed the unused one. The Rust flavor takes no
  third-party reactive runtime.
- **Checked snippets in all five flavors.** The other reactive flavors differ from
  TypeScript only in the operator, and the table names it.
- **A benchmark case for series ingestion.** No library path changes, so it would time
  recipe code.
