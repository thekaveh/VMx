# ADR 0278 — Command disposal and `NotificationHub` calls are call-fed

- **Status:** Accepted
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 03 §3.6, chapter 16 §2.3, chapter 12 `CMD-021` and `NOTIF-023`)
- **Amends:** [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md) (the closed call-fed list and the channel list). Related: [ADR-0108](0108-best-effort-terminal-disposal.md), [ADR-0257](0257-notification-vm-timer-failures-are-contained.md), #1847, #1876.

## 1. Context

Chapter 03 §3.6 sorts subscriber failures into a call-fed route, where C# and Python
rethrow to the caller, and a stream-fed route, where the failure never reaches the
caller. The call-fed list does not name command disposal or the `NotificationHub`
`Post`, `Resolve` and `Dispose` calls, and the `Pending` channel is listed only since
ADR-0274. C# and Python already rethrow from these calls, and their tests require it.
In C# `NotificationVM.ResolveWith` (and Python `_resolve_with`), a `Resolve` that throws
skips the resolution changes, unlike `Dismiss`, which raises them in a `finally` since
ADR-0257.

## 2. Decision

1. **Command disposal is call-fed.** Disposing a command (relay, parameterized, async,
   or wrapper) delivers its final `CanExecuteChanged` on the call-fed route. C# and
   Python run every handler, finish the disposal, then rethrow the first failure.
   TypeScript, Swift and Rust return normally.
1. **`NotificationHub.Pending` is a listed channel, and `Post`, `Resolve` and `Dispose`
   are call-fed.** C# and Python rethrow the first `Pending` subscriber failure after the
   hub has committed the change and completed the waiters. A `NotificationVM` timer or
   decay tick stays stream-fed (ADR-0257).
1. **No queued snapshot is dropped.** Rules 1 and 2 of §3.6 apply to `Pending`. #1876
   implements them in C# and Python: each subscriber receives each snapshot, and a
   failure drops no snapshot queued behind it.
1. **State first in `ResolveWith`.** C# `ResolveWith` and Python `_resolve_with` raise
   the resolution changes even when `Resolve` throws, as `Dismiss` does since ADR-0257
   (§3.6 rule 3).
1. `ExpandableState` keeps its own disposal rule (chapter 05 §8.1); §3.6 refers to it.

**Why:** every other disposal in §3.6 is already call-fed (collections, containers,
`DerivedProperty`, `SearchableState`), and ADR-0108 makes VM teardown rethrow the first
failure. Command disposal is the same kind of call. `Post`, `Resolve` and `Dispose` are
direct calls with a caller to report to, which is the §3.6 definition of call-fed. The
timer path has no caller, which is why ADR-0257 made it stream-fed. No behavior changes
except the `ResolveWith` defect: the C# and Python tests already pin the rethrow, and the
other three flavors already return normally.

## 3. Consequences

- C# and Python change code in one place: the resolution changes of `ConfirmationVM`
  are raised even when the hub's resolve throws.
- The call-fed list of §3.6 names command disposal, `Post`, `Resolve` and `Dispose`.
- TypeScript, Swift and Rust gain conformance tests only.

## 4. Rejected alternatives

- Stream-fed for these calls. It changes released C# and Python behavior and four tests,
  and a disposal or resolve that fails would report nothing to the caller that caused it.
- Excluding `Pending` from §3.6. It leaves the channel with no failure rule, which is the
  gap #1876 reports.
