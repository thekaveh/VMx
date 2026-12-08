# ADR 0262 — Notification remaining time stays within the lifespan, and Python claims a resolution under a lock

- **Status:** Accepted
- **Date:** 2026-12-01
- **Spec version:** 3.30.0 (chapter 16 §6, the `RemainingTime` shape line and a new paragraph; no conformance ID is added)
- **Related:** [ADR-0197](0197-notification-state-stops-at-resolution-and-hub-dispose.md) (render state after resolution), [ADR-0225](0225-swift-notification-scheduler-parameter.md) (the Swift no-lock rule), [ADR-0257](0257-notification-vm-timer-failures-are-contained.md) (timer failures are contained), issue #1860, issue #1640.

## 1. Context

Spec chapter 16 §6 clamps `Opacity` to [0.0, 1.0], but it does not bound
`RemainingTime` by `Lifespan`. The C#, Python and TypeScript notification VMs
computed the remaining time as `Lifespan - (now - start)` and clamped only the
result at zero. A clock that reads before the start instant then gave a
remaining time above `Lifespan`, and an `Opacity` above 1.0. Swift clamped its
`opacity` on both sides. Rust saturated the elapsed time at zero, so its
remaining time stays within `[0, Lifespan]`.

Python `NotificationVM` also checked and then set its resolved flag without a
lock. Its lifespan timer and its decay tick can run on a thread that is not the
thread of a dismiss, for example the timer thread of a `threading.Timer`-based
scheduler. A dispose on another thread could dispose the change subject between
the disposed check and the change. C# claims the resolution under a gate, Rust
uses a mutex, and TypeScript runs on one thread.

## 2. Decision

1. **The remaining time is bounded by the lifespan.** The elapsed time is never
   negative: a clock that reads before the start instant counts as the start
   instant. So `RemainingTime` stays within `[0, Lifespan]`, and at a clock
   before the start it reads `Lifespan`. This is the rule that Rust already
   applies with its saturating subtraction. Spec chapter 16 §6 states it.
1. **`Opacity` is clamped to [0.0, 1.0] in every flavor.** The zero-lifespan
   guard still returns 0.0. With the bound of rule 1, the clamp never changes a
   value, but it keeps the stated range without relying on that bound.
1. **Python claims the resolution under one lock.** `NotificationVM` holds a
   `threading.Lock` for the resolution claim (the check of the disposed and
   resolved flags, the write of the resolved flag, the kept render state and the
   detach of the timer and the decay tick), for the expiry flag, for disposal,
   and for the read of `remaining_time`. The lock is never held while the hub or
   a change subscriber runs. The timer and the subscriptions are disposed after
   the lock is released. The public surface does not change.

**Decision record (2026-12-04).** The owner accepted rules 1 to 3 as written and
chose Option A for the Python threading rule, under the standing instruction to
proceed with the recommended options. The lock also covers the read of
`remaining_time` and the timer attach, and that extra locking stays.

## 3. Consequences

- A view that binds `Opacity` receives a value in [0.0, 1.0] in every flavor,
  and `RemainingTime` never exceeds the lifespan. The clock-before-start case
  changes from an out-of-range value to the full lifespan.
- The value kept at resolution or disposal comes from the same bounded
  computation, so ADR-0197 and the `NOTIF-019` values stay as they were for any
  clock that does not read before the start.
- Python gains a lock on the resolution path. The lock covers only the claim and
  the flags. A reader of `remaining_time` waits for a claim in progress, and no
  callback runs under the lock, so a re-entrant call from a subscriber or from
  `hub.resolve` does not deadlock.
- Swift is changed only in `computeRemaining()`, to match rule 1. Its
  `opacity` already clamped.
- The Swift no-lock rule of ADR-0225 stands. ADR-0225 rejected a lock for Swift
  because a lock would not order the timer callbacks against the view's own
  reads. That reason also holds for Python. The lock is still chosen for Python,
  because a Python timer can fire on another thread from its injected scheduler,
  and the claim must then be single. The lock does not order a timer callback
  against a view's reads. The caller still does that.

## 4. Rejected alternatives

- **Leave `RemainingTime` unbounded and state that it can exceed `Lifespan`.**
  Rust and the rest of the rule set keep the value within the lifespan, and a
  remaining time above the lifespan contradicts the decay from `Lifespan` to 0.
  The rule of this ADR is the simpler one, and it matches Rust.
- **Clamp only the result of `ComputeRemaining()` at `Lifespan`.** The two forms
  give the same value for every input. Clamping the elapsed time is the form
  that Rust uses, so the flavors read the same.
- **Document a serial-scheduler rule for Python, as ADR-0225 does for Swift.**
  That rule asks each caller to pass a scheduler that runs on the thread that
  uses the VM. A `threading.Timer` scheduler, as the Textual showcase uses,
  does not meet it, and the lock removes the duplicate change without a
  caller-side rule. The lock is also the form that C# and Rust already use.
