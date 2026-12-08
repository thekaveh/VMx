# ADR 0277 — TreeSelection.CurrentChanged isolates subscriber failures

- **Status:** Accepted
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 03 §3.6, chapter 18 §10.3, `HIER-046`)
- **Extends:** [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md). Related: [ADR-0164](0164-tree-selection-helper.md), #2302.

## 1. Context

`TreeSelection.CurrentChanged` is a raw subject. In C# and Python, a subscriber that
throws stops the later subscribers from receiving that change. In C# the throwing
subscriber is also detached, because the Rx `AsObservable` safeguard disposes it.
TypeScript (rxjs reports the failure), Swift and Rust already deliver to every
subscriber. A view model and a view can both observe one selection, so a failing
observer must not leave the other one showing a stale node. Chapter 18 §10.3 says
every subscriber receives the changes in the order they happened, but the chapter 03
§3.6 channel list (ADR-0191) does not name `TreeSelection`.

## 2. Decision

`TreeSelection.CurrentChanged` follows chapter 03 §3.6 (ADR-0191). A `Select`,
`Clear` or `Dispose` call is call-fed: C# and Python deliver to every subscriber and
then rethrow the first failure to the caller. A clear that a hub message causes is
stream-fed, so its failure never reaches the hub publisher. TypeScript, Swift and
Rust keep their behavior. C# uses `IsolatedObservable` with a capture of the first
`OnNext` failure, and Python uses `FanOutSubject`.

## 3. Consequences

- C# and Python change code. A failing subscriber no longer stops the later
  subscribers, and it is no longer detached.
- C# and Python keep their caller-visible failures: `Select`, `Clear` and `Dispose`
  rethrow the first failure after every subscriber has run.
- TypeScript, Swift and Rust gain conformance tests only.

## 4. Rejected alternatives

- A hand-written fan-out with no spec change. It leaves the channel outside chapter 03
  §3.6, so nothing states the rule for the other three flavors.
- Accept the Rx behavior and record a divergence. It contradicts chapter 18 §10.3, and
  three flavors already comply.
