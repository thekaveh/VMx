# ADR 0343 — Manual dispatcher queue counts, and no test matchers

- **Status:** Accepted (Decision rule 4 amended by ADR-0475)
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0017](0017-null-object-services.md),
  [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md), #1670,
  #367

## 1. Context

A test that ends with dispatcher work still queued can pass while a change
never ran. Rust's `ManualDispatcher` reports its queue with `queued_len()`,
`foreground_queued_len()` and `background_queued_len()`, and its tests assert
them. The TypeScript and Swift `ManualDispatcher` reported no count, so only
Rust could catch this.

The TypeScript testing helpers return records and import no test runner
(`docs/maintenance/2026-08-11-typescript-testing-utilities-pilots.md` §4). The
examples do not import `@thekaveh/vmx/testing` and do not hand-write a dialog
double. C# and Python have no public manual dispatcher; their test suites use
private ones. Public testkits for those flavors belong to #367.

## 2. Decision

1. The TypeScript `ManualDispatcher` (`@thekaveh/vmx/testing`) and the Swift
   `ManualDispatcher` (`VMx`) add three read-only members:
   `queuedCount`, `foregroundQueuedCount` and `backgroundQueuedCount`. They
   mirror the Rust counts.
1. Rust keeps `queued_len`, `foreground_queued_len` and
   `background_queued_len`. Each flavor keeps its idiomatic names (ADR-0006).
1. VMx adds no message script (`expect` and `expectNoMore`), no quiescence
   assert and no scripted dialog-service double. A test compares the whole
   recorded list and asserts `queuedCount` is 0 with its own runner.
1. C# and Python get no change.

## 3. Consequences

- A TypeScript count includes a delayed action and excludes a cancelled one.
  Every TypeScript count is 0 after `dispose()`.
- A whole-list comparison already fails on an extra recorded message, so no
  message script is needed.
- `NullDialogService` (ADR-0017) stays the null object. A test that needs a
  dialog implements `IDialogService` itself.
- No conformance ID is added: the testing helpers are not normative.

## 4. Rejected alternatives

- **A message script with `expect` and `expectNoMore`:** the whole-list
  comparison already fails on an extra message, and a script adds a second
  assertion style.
- **An `assertQuiescent(dispatcher)` helper:** a matcher in disguise. The count
  plus `expect(...).toBe(0)` covers it.
- **A scripted dialog-service double:** no consumer need. A test implements
  `IDialogService` itself.
- **Message checks on the Rust `MessageRecorder`:** Rust already exposes
  `messages()` for whole-list comparison.
