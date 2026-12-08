# ADR 0274 — A failing Pending subscriber drops no snapshot

- **Status:** Accepted
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 03 §3.6; chapter 16 §2.3 and §9; chapter 12 `NOTIF-022`)
- **Extends:** [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md) (channel list). Related: ADR-0197, ADR-0220, ADR-0239, #1876, #1847.

## 1. Context

In C# and Python, the notification hub's drainer stopped when a `Pending` subscriber
failed. It abandoned every snapshot queued behind that delivery and gave the failure to
each queued caller, and the subscribers after the failing one missed the snapshot. A
dropped snapshot can hide a resolution, so `Pending` could replay a stale list and a
`NotificationVM` could miss its resolution. TypeScript, Swift and Rust already delivered
every snapshot.

## 2. Decision

`Pending` joins the chapter 03 §3.6 channel list: every subscriber receives each snapshot,
and no subscriber is detached. A failure drops no queued snapshot. The drainer keeps
delivering the queue in order. Each failure stays with the snapshot whose delivery failed:
a caller that waited raises only its own snapshot's failure, and the drainer's own call
raises the first failure among its own snapshot and the snapshots queued by callers that
did not wait. A queued `Dispose` still completes `Pending` once.

## 3. Consequences

- C# and Python change code. TypeScript, Swift and Rust already meet the rule.
- The route of a failure stays as it is: C# and Python rethrow, and TypeScript, Swift and
  Rust return normally.
- A stale `Pending` no longer keeps a resolved notification on screen.

## 4. Rejected alternatives

- Keep abandoning the queue. A dropped snapshot can hide a resolution.
- Detach a failing subscriber. ADR-0191 forbids detaching a library-channel subscriber.
- Give the failure to every queued caller. A caller would raise a failure that belongs to
  another post.
