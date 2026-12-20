# ADR 0410 — `Reset` publishes nothing after a cleanup callback that changes the resource

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (chapter 23 §4 and §11; chapter 12 `ARES-021`)
- **Amends:** [ADR-0303](0303-async-resource-reset-intent.md) §2 item 2.
- **Related:** [ADR-0100](0100-async-resource-vm.md), #1622, #2747.

## 1. Context

ADR-0303 §2 item 2 says that `Reset` publishes one `State` property-change. A
reset installs `Idle`, releases the lock, cancels the current operation and both
async commands, calls the cleanup callback (`CleanupValue`), and then publishes.
The ADR gives no rule for a cleanup callback that changes the resource.

A load that starts during the callback changes the state to `Loading` and
publishes that change. C# and Swift then published `State` again with no check,
so observers saw a second `State` change, which read `Loading`, and three more
`CanExecuteChanged` raises. Python, TypeScript and Rust published only while the
reset was still the latest change, so they published nothing. No spec text or
ADR stated either rule. The verification pass of #1622 on 2026-12-12 found the
difference by reading the five `Reset` bodies.

## 2. Decision

Owner decision, 2026-12-13: option A.

ADR-0303 §2 item 2 is amended. After the cleanup callback returns, `Reset`
publishes its `State` change only if the resource is not disposed and the
reset's operation identity is still the current one. If the callback starts an
operation or disposes the resource, the reset publishes nothing further. A
started operation publishes its own `State` change, and a disposed resource
publishes none. Observers get one `State` change per state change.

C# and Swift take the guard that Python, TypeScript and Rust already have. C#
stores the identity after it advances it and checks `_resourceDisposed` and the
identity under `_resourceGate` before it publishes. Swift does the same under
`resourceLock`.

Rejected:

- **B. Record the difference.** Observers in C# and Swift keep a duplicate
  notification that reads a state the reset did not install.
- **C. Always publish.** It removes the guard in Python, TypeScript and Rust and
  adds the duplicate notification there.

## 3. Consequences

- Chapter 23 §4 states the rule, and `ARES-021` tests it in all five flavors: a
  reset whose cleanup starts a load produces exactly one `State` change, and
  `State` reads `Loading`.
- `ARES-016` and `ARES-017` keep their meaning. A reset whose callback does not
  change the resource still publishes one `State` change.
- A cleanup callback that disposes the resource was already silent in C#: the
  base drops property changes after disposal, and a disposed command ignores
  `RaiseCanExecuteChanged`. The guard now states that rule directly.
- The public API does not change in any flavor.
