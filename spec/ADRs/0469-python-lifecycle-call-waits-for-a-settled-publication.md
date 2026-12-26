# ADR 0469 — In Python, another thread's lifecycle call waits for a settled publication

- **Status:** Accepted (extended by ADR-0487)
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 02 §2.4; chapter 03 §4.1)
- **Extends:** [ADR-0172](0172-one-wait-for-graph-per-flavor.md). Related:
  [ADR-0047](0047-v3-lifecycle-threading-semantics.md),
  [ADR-0117](0117-callback-safe-lifecycle-publication.md), #2850, #3162.

## 1. Context

A transition commits its settled status, publishes it, and then clears its in-flight guard.
So a thread that received `Constructed` could call `destruct()` or `reconstruct()` before the
guard was clear, and the call raised `StatusTransitionError`. On free-threaded CPython 3.14t,
two Python tests failed at random for this reason.

Chapter 02 §2.4 says that an unrelated foreign call waits. It did not say what a lifecycle
call does in this window.

The refusal on the delivering thread is on purpose. An observer of a settled status cannot
start the next transition from inside the delivery. TypeScript and Swift test this.

## 2. Decision

1. In Python, a `construct()`, `destruct()` or `reconstruct()` from another thread waits while
   the last transition publishes its settled status. The state that the call then finds decides
   it.
1. A call on the thread that delivers the publication does not wait. The guard refuses it,
   unless chapter 02 §4 makes it a no-op.
1. The wait is an edge of the wait-for graph. The thread that committed the status owns it. A
   wait that would close a cycle is refused with `StatusTransitionError`.
1. While the hook or the child walk runs, every call is still refused at once (`LIFE-008`).

## 3. Consequences

- A thread that saw `Constructed` can call `destruct()` with no retry.
- The graph sees only the waits of the library. An observer that blocks on another thread,
  while that thread calls the lifecycle of the same view-model, hangs. `dispose()` already
  works this way.
- C# and Swift still refuse the call from another thread, and Rust admits both calls. #3162
  tracks one rule for all flavors. This ADR adds no conformance ID, because an ID needs a test
  in every flavor.

## 4. Rejected alternatives

- **Clear the guard before the publication.** An observer could then start a transition from
  inside the delivery, which three other flavors refuse on purpose.
- **Refuse the call and document a retry.** The caller cannot know when the guard clears.
