# ADR 0406 — Python notification post works without a running event loop

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 16 §2.1, §3; chapter 12 `NOTIF-027`). The spec version does not move.
- **Related:** [ADR-0013](0013-notification-service.md),
  [ADR-0017](0017-null-object-services.md),
  [ADR-0231](0231-python-hub-type-parameter-default.md),
  [ADR-0300](0300-swift-non-suspending-notification-post.md), #1641, #1857.

## 1. Context

Python `NotificationHub.post` and `NullNotificationHub.post` call
`asyncio.get_running_loop()` before anything else and return an
`asyncio.Future[NotificationReaction]` bound to that loop. A synchronous caller
with no running loop, such as a tkinter callback, a console script or a plain
test, gets `RuntimeError: no running event loop`, and nothing is posted. The
null hub, which ADR-0017 defines as a safe no-op, raises too. `resolve` and
`dispose` complete the future with `call_soon_threadsafe` on its loop, and a
closed loop needs a special case.

C# `Post` returns a `Task`, TypeScript a `Promise`, and Rust `post` returns the
`Notification` while `post_with_waiter` returns a waiter with a blocking
`wait()`. None of them needs a loop. Swift `post` is `async`; ADR-0300 added the
non-suspending `postWithoutWaiting(_:)` and left the all-flavor rule and its
conformance ID to #1857. Chapter 16 §2.1 states no loop precondition, and no
`NOTIF` ID tests a post from synchronous code.

## 2. Decision

Owner decision, 2026-12-13.

1. Python `post` returns `NotificationFuture`, a public subclass of
   `concurrent.futures.Future[NotificationReaction]` exported from
   `vmx.notifications`. Its one extra method, `__await__`, awaits it on
   whatever loop is running (`asyncio.wrap_future`). `NotificationHub.post`,
   `NullNotificationHub.post` and `INotificationHub.post` return it.
   `post`, `resolve` and `dispose` work from any thread, with or without a
   running loop. `result(timeout)` blocks until the reaction arrives, like the
   Rust `wait()`.
1. Chapter 16 §2.1 gains the rule for every flavor: a caller MAY post from
   synchronous code, `Post` needs no running event loop or async runtime on the
   calling thread, and the notification is in the pending list when the call
   returns. Swift meets it with `postWithoutWaiting(_:)`. §3 states that the
   null `Post` works from any thread with no running loop.
1. Chapter 12 §19 gains `NOTIF-027`, with a synchronous test in C#, Python,
   TypeScript, Swift and Rust.
1. The return-type change is a Python source break. It is marked
   `**BREAKING:**` in the Python `[3.30.0]` CHANGELOG section, which ships as
   the next Python major (ADR-0231). No version moves.

## 3. Consequences

- A synchronous Python caller can post to `NotificationHub` and to
  `NULL_NOTIFICATION_HUB`. The notification is pending when `post` returns.
- `concurrent.futures.Future.set_result` is thread-safe, so `resolve` and
  `dispose` complete the future directly from any thread. The
  `call_soon_threadsafe` route and its closed-loop case are gone. A cancelled
  future ignores a later `resolve` or `dispose`.
- The future can be awaited on any running loop, not only the loop that was
  running at the post. `await hub.post(n)`, `asyncio.wait_for`,
  `asyncio.gather`, `done()`, `cancel()` and the re-post rule of §2.1 keep
  working, so `make_confirm` is unchanged.
- `result()` on a pending future now blocks instead of raising
  `InvalidStateError`; a caller passes a timeout or checks `done()` first.
  `get_loop()` no longer exists, and `asyncio.Future[NotificationReaction]`
  annotations become `NotificationFuture`.
- `add_done_callback` callbacks now run on the thread that resolves or disposes,
  not on the event loop.
- The Python API baseline records the three `post` return types and the new
  class. The other flavors change only their tests.

## 4. Rejected alternatives

- Keep `asyncio.Future` and create it on the VMx background loop when no loop
  runs: a caller on another loop cannot await it, every loop-less post starts a
  thread, and there is no blocking read.
- Return a plain `concurrent.futures.Future`: `await hub.post(n)` stops working,
  and `make_confirm`, `NOTIF-001` and most tests await it.
- A `loop=` argument on `post`: every caller must find a loop, and the null hub
  still needs one.
- No conformance ID: no test would show that a loop-less post works in every
  flavor, and ADR-0300 deferred its ID to this decision.
