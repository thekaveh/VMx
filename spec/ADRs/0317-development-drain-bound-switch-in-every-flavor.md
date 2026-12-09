# ADR 0317 — The development drain bound has a per-hub switch in every flavor

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 03 §3.3 and §8; chapter 12 `HUB-015`)
- **Extends:** [ADR-0082](0082-message-hub-transactions.md) §2.4.
- **Amends:** [ADR-0256](0256-python-development-drain-bound-is-opt-in.md) §2.3. Related: #2502, #1761, #1910, #2498.

## 1. Context

ADR-0082 §2.4 bounds one drain cycle in a development build. After 10,000
deliveries in one drain, with messages still queued, the hub reports the queued
message types and drops the queue. The bound is a cycle detector, not a limit: a
finite batch above 10,000 messages is valid. A game that loads a map in one
`batch` can exceed it.

C#, Swift and Rust apply the bound only in their build configuration (`DEBUG`,
`debug_assertions`), and no hub can change that. ADR-0256 §2.3 kept those
build-configuration switches as they were. The effect is measurable: in Rust,
10,001 batched sends panic in a debug build after 10,000 deliveries, and all of
them arrive in a release build. Rust's only workaround turns off every debug
assertion in the crate.

Python and TypeScript already take a per-hub switch (ADR-0256 and chapter 03
§3.3), so the five flavors differ on this rule.

## 2. Decision

- Each flavor sets the bound for one hub, in any build: Rust
  `MessageHub::with_development_diagnostics(bool)`, C#
  `new MessageHub(bool developmentDiagnostics)`, and Swift
  `MessageHub(developmentDiagnostics:diagnosticHandler:)`. The existing
  constructors keep the build-configuration default. This amends ADR-0256 §2.3:
  the build-configuration switches stay the default, and they are no longer the
  only switch.
- Swift: an overflow on a hub with no diagnostic handler calls
  `preconditionFailure`, which traps in every build, so an explicit opt-in is
  never silent. A default `DEBUG` hub traps as before. `assertionFailure` does
  not trap under `-O`, so an opt-in in a release build would drop the queue with
  no report.
- Chapter 03 §3.3 states the switch and its defaults. Chapter 12 gains
  `HUB-015`: a hub built with development diagnostics off delivers 10,001
  batched messages, in any build configuration. Chapter 03 §8 maps `HUB-015` to
  §3.3.

## 3. Consequences

- Defaults are unchanged in all five flavors. A debug build of C#, Swift or Rust
  still bounds a drain, and a release build still does not. The bound value
  stays 10,000 (ADR-0268).
- A hub built with development diagnostics on bounds its drains in a release
  build. That is the only way to get the bound in a release build.
- A hub built with the bound off has no cycle detection. A publish cycle on it
  does not stop, as with a default Python run (ADR-0256 §3).
- In a release binary, each delivery of C#, Swift and Rust tests one flag. The
  bookkeeping that names the queued message types runs only for a hub with the
  bound on.
- The public API of C#, Swift and Rust gains one constructor or initializer each.
  Existing calls compile and behave as before.

## 4. Rejected alternatives

- Keep the build-only switches (ADR-0256 §2.3 as it stands). A batch above
  10,000 messages then cannot run in a debug build. In Rust the only workaround
  turns off every debug assertion.
- A configurable bound value. Issue #1761's scope excludes it, and a higher value
  only moves the problem.
- Use `assertionFailure` for a Swift overflow on an opt-in hub with no diagnostic
  handler. It does not trap under `-O`, so a release build would drop the queue
  with no report.
