# ADR 0280 — The notification-hub delivery wait joins the wait-for graph

- **Status:** Accepted (§2 item 3 amended by ADR-0411)
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 03 §4.1, chapter 16 §2; chapter 12 `NOTIF-024`)
- **Extends:** [ADR-0172](0172-one-wait-for-graph-per-flavor.md). Related: #1877, #1876.
- **Amends:** [ADR-0209](0209-rust-stream-and-recompute-waits-join-the-wait-for-graph.md) §3.

## 1. Context

A `NotificationHub` `Post`, `Resolve` or `Dispose` on a second thread waits for the
drainer, the thread that is delivering the hub's pending snapshots, to deliver its own
snapshot. ADR-0172 requires every blocking wait between VMx-owned resources to join the
process-wide wait-for graph. This wait recorded no edge, so a notification hub and a
message hub used from two threads could deadlock. In Rust the same wait also stopped the
one `vmx-timer` thread, so every scheduled action in the process stopped with it.

## 2. Decision

1. **Refused wait.** When recording the edge would close a cycle, the call does not
   block. It returns at once. Its snapshot stays queued, and the drainer delivers it in
   order. The refused call reports no delivery failure: its snapshot is handled like a
   snapshot queued by a caller that does not wait, and a failure is raised by the
   drainer's own call in C# and Python (#1876). This is the `ValueStream` row of chapter
   03 §4.1 (ADR-0209).
1. **Edge before the drainer reads the wait.** The edge is recorded under the hub's lock,
   in the step that queues the snapshot, so the drainer reads the wait decision after it
   is settled. The edge names the drainer as the owner of the snapshot's delivery record.
   The drainer releases the edges on a delivery record before it signals that record, on
   every path.
1. **C# access to the graph.** `VMx.csproj` grants `VMx.Notifications` internal access.
   Because `VMx.Notifications` packs with `VMx >= 3.30.0`, the members it calls
   (`WaitForGraph.Shared`, `TryBeginWait(object, int, int)`, `EndWait(int)` and
   `ReleaseWaiters(object, int, int, IReadOnlyDictionary<int, int>?)`) keep their
   signatures until the next VMx major. A comment on each member records this.
1. **The rule applies in every threaded flavor.** C#, Python, Swift and Rust join the
   graph. TypeScript is single-threaded and asserts that a `Post` from inside a `Pending`
   subscriber returns before its snapshot is delivered.

**Why:** ADR-0172 says every blocking wait between VMx-owned resources joins one graph,
and the reproduction in #1877 is a real two-thread deadlock in every threaded flavor. The
`ValueStream` result is the closest precedent and keeps snapshot order. The internal
access keeps the graph out of the public API: the graph is one process-wide object, so
`VMx.Notifications` cannot keep its own.

## 3. Consequences

- A cross-thread notification-hub wait that closes a cycle returns at once; the snapshot
  is delivered later, in order.
- The public API does not change. The four C# members are internal and frozen for the
  `VMx.Notifications` dependency.
- The Rust `NotificationVm` expiry on the timer thread no longer blocks the process.

## 4. Rejected alternatives

- Raising an error on a refused wait. The call did nothing wrong, and no other chapter 03
  §4.1 row raises.
- A public `WaitForGraph` type. It exposes threading internals to every consumer and adds
  public API to keep.
- Leaving the waits out. The deadlock stays.
