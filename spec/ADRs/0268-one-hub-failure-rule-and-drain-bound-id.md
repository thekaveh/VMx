# ADR 0268 — One hub failure rule, and the development drain bound gets a value and an ID

- **Status:** Accepted
- **Date:** 2026-12-05
- **Spec version:** 3.30.0 (chapter 03 §3.3, §3.4 and §8; chapter 12 `HUB-014`)
- **Extends:** [ADR-0082](0082-message-hub-transactions.md) §2.5. Related:
  [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md),
  [ADR-0256](0256-python-development-drain-bound-is-opt-in.md), #1761.

## 1. Context

Chapter 03 states the subscriber-failure rule twice. §3.4 says the hub MUST swallow
a subscriber's exception. §3.6 (ADR-0191) gives each flavor its own route for the
same failure: C# discards it, Python logs it, TypeScript reports it, and Rust
catches it. §3.3 puts two MUSTs on the development drain bound (a value and a
diagnostic) with no value and no conformance ID, although all five flavors use
10,000 deliveries and test the bound without an ID.

## 2. Decision

Keep one failure rule, the one in §3.6. §3.4 states no route of its own. A
subscriber whose handler raises follows §3.6, and its failure takes the stream-fed
route, so it never reaches the caller of `Send`.

§3.3 states the bound. Development builds MUST bound a single drain cycle at
10,000 deliveries. When the bound is reached with messages still pending, the hub
abandons the pending queue and emits the diagnostic that names the queued message
types (ADR-0082 §2.4). The value stays 10,000, and no route changes.

Chapter 12 gains `HUB-014`, "The development drain bound reports a publish cycle".
Chapter 03 §8 maps `HUB-007` to §3.6 and `HUB-014` to §3.3. Each flavor's existing
bound test carries the ID.

## 3. Consequences

- No behavior changes in any flavor. The value and the routes are as they were; the
  text now states them.
- C# runs its development-build test in a Debug CI step (`Test development-build diagnostics`), because the library has no per-hub development switch yet. Release
  compiles the bound out.
- The spec has one subscriber-failure rule, so a later change to a flavor's route
  needs its own ADR.
