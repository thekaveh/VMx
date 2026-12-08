# ADR 0300 — Swift gains a non-suspending notification post

- **Status:** Accepted
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 16 §2 and §3)
- **Amends:** [ADR-0063](0063-swift-notifications-dialogs-divergences.md) §2.3 and §2.6. Related:
  [ADR-0017](0017-null-object-services.md), #547, #1641, #1857.

## 1. Context

Swift's `NotificationHubProtocol.post(_:)` is `async` and suspends until the notification is resolved
or the hub is disposed. A caller that only shows a toast had to start a `Task` for each post, and a
`Task`-based helper in the Notes Showcase moved delivery to another thread (#547). C#, Python,
TypeScript and Rust already enqueue inside a synchronous call; only Swift suspends.

## 2. Decision

Swift adds `func postWithoutWaiting(_ n: Notification)` as a requirement of `NotificationHubProtocol`,
with no default implementation. `NotificationHub` and `NullNotificationHub` implement it. The member
adds the notification to the pending list and enqueues the new snapshot before it returns, gives the
caller no reaction, and does nothing for a notification that is already pending or after dispose.
It is recorded in spec 16 §2 and §3.

## 3. Consequences

- One Swift member. A type outside VMx that conforms to `NotificationHubProtocol` must implement it,
  which is a Swift 4.0.0 source break (README §6.1).
- The `async` `post` is unchanged. The member's name says what differs from `post`, so no overload is
  needed.
- The member is a Swift flavor surface member. C#, Python, TypeScript and Rust need no change, because
  their `Post` already returns without suspension.

## 4. Rejected alternatives

- A protocol extension whose body is `Task { await post(n) }`: it captures a non-`Sendable` hub and
  moves delivery to another thread, the cause of #547.
- A synchronous overload named `post`: ambiguous between synchronous and asynchronous contexts.
- A NOTIF conformance ID in this change: Python cannot pass one until #1857 lands.
