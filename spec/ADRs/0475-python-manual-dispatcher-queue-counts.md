# ADR 0475 — The Python `ManualDispatcher` reports queue counts

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (flavor decision; no spec chapter change)
- **Extends:** [ADR-0351](0351-python-testing-module.md)
- **Amends:** [ADR-0343](0343-manual-dispatcher-queue-counts-and-no-test-matchers.md) (Decision
  rule 4). Related: [ADR-0006](0006-idiomatic-api-per-language.md), #2996, #367, #1670.

## 1. Context

A test that ends with dispatcher work still queued can pass while a change never ran.
ADR-0343 gave the TypeScript and Swift `ManualDispatcher` the queue counts that Rust already
had. It gave Python none, because Python had no public manual dispatcher then. Two days
later ADR-0351 added one in `vmx.testing`, without a count.

## 2. Decision

1. The Python `ManualDispatcher` gets three read-only properties: `queued_count`,
   `foreground_queued_count` and `background_queued_count`. `queued_count` is the sum of the
   other two.
1. The counts follow the TypeScript rule: a delayed item counts, a cancelled item does not,
   and each count is 0 after `dispose()`.
1. C# still gets no change. It has no public manual dispatcher.

## 3. Consequences

- A Python test can end with `assert dispatcher.queued_count == 0`.
- The count reads the private queue and lock of the reactivex scheduler, because the
  scheduler has no public length. The tests of `vmx.testing` pin the counts, so a reactivex
  release that renames these members fails them.

## 4. Rejected alternatives

- **Record that Python has no count.** The reason of ADR-0343 for the counts holds for Python
  in the same way.
- **Count the items in `ManualDispatcher` itself.** It would have to wrap each scheduled
  action and each disposable of both schedulers.
