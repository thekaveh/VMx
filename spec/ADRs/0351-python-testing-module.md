# ADR 0351 — Python ships a `vmx.testing` module; C#, Swift and Rust get no testkit until two consumers need one

- **Status:** Accepted (extended by ADR-0475)
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (flavor decision; no spec chapter change)
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md), #367, #323, #84.

## 1. Context

Only TypeScript ships a testkit (`@thekaveh/vmx/testing`). Python consumers rebuild
the same pieces by hand: a deterministic dispatcher, a hub with an immediate
dispatcher, and recorders that subscribe to `hub.messages` and filter
`PropertyChangedMessage` themselves. The Textual showcase repeats that filter in
five tests. The library's own `TestDispatcher` lives under `langs/python/tests/`,
outside the wheel.

## 2. Decision

1. Python gets a maintained `vmx.testing` module in the existing `vmx` wheel. It
   imports only `vmx` and `reactivex`, and no test framework.
1. Its surface is the portable subset of the TypeScript testkit: `ManualDispatcher`,
   `TestServices` with `create_test_services()`, `PropertyChangeRecorder` with
   `record_property_changes()`, and `CollectionChangeRecorder` with
   `record_collection_changes()`. Command doubles, `RecordingMessageHub`,
   `ObservableListRecorder` and `FormHarness` are not ported now.
1. C#, Swift and Rust get no testkit now. A flavor gets one only when two
   independent consumers of that flavor show the same hand-written helper. Until
   then their docs point at the existing public pieces: Rust and Swift ship
   `ManualDispatcher` in the main library.

The root `vmx` package does not re-export `vmx.testing`, so importing `vmx` does not
load it.

## 3. Consequences

- The API baseline `langs/python/api/vmx.api.txt` gains the `vmx.testing` names.
- The helpers use `reactivex.scheduler.HistoricalScheduler`, which is already a
  runtime dependency. No new dependency is added.
- A second flavor testkit needs a new ADR with the two consumers named.

## 4. Rejected alternatives

- **A separate `vmx-testing` package.** It would be a new published package for four
  small helpers. The TypeScript precedent is a subpath of the main package.
- **Testkits in all four non-TypeScript flavors now.** There is no consumer evidence
  outside Python, and four more public surfaces would need to stay in step.
- **Porting the whole TypeScript testkit to Python.** Command doubles and
  `FormHarness` have no Python consumer evidence.
- **Spec chapters or conformance IDs for testkits.** The TypeScript subpath has none
  either. Testkits are flavor conveniences (ADR-0006).
