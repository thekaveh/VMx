# ADR 0275 — The expandable state change stream is stream-fed

- **Status:** Accepted
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 03 §3.6, chapter 05 §8.1; chapter 12 `EXP-009`)
- **Extends:** [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md). Related: ADR-0159, ADR-0257, #1882.

## 1. Context

`ExpandableState` sends each change on one raw subject. Its command triggers and its
consumers subscribe to that subject. A consumer that subscribed first and threw stopped
the loop, so the triggers did not see the change, and a control bound to the expand,
collapse or toggle command kept a stale enabled state. `DerivedProperty.ValueChanged`
already isolates its subscribers as a stream-fed channel.

## 2. Decision

`ExpandableState.IsExpandedChanged` joins the library channels of chapter 03 §3.6 as a
stream-fed channel: a verb call (`Expand`, `Collapse`, `ToggleExpansion`) is a source
emission, so a subscriber failure never reaches the caller. C# exposes the stream through
`IsolatedObservable<bool>`, and Python sends through `FanOutSubject` and exposes
`isolated(...)`. The command triggers keep subscribing to the raw subject.

## 3. Consequences

- C# and Python change code. Swift, TypeScript and Rust already meet the rule.
- A subscriber failure no longer stops the expansion command triggers.

## 4. Rejected alternatives

- A new C# helper for this channel. `IsolatedObservable` already serves `DerivedProperty`.
- Leave the stream unisolated and document the failure. A control would keep a stale state.
