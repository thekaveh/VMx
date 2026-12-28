# ADR 0487 — An observer of a settled status cannot start the next transition

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 02 §2.4; chapter 03 §4.1; chapter 12 `LIFE-026`)
- **Extends:** [ADR-0469](0469-python-lifecycle-call-waits-for-a-settled-publication.md)
  and [ADR-0172](0172-one-wait-for-graph-per-flavor.md). Related:
  [ADR-0047](0047-v3-lifecycle-threading-semantics.md),
  [ADR-0053](0053-swift-converge-illegal-transition-and-non-child-current-to-throw.md),
  [ADR-0117](0117-callback-safe-lifecycle-publication.md),
  [ADR-0203](0203-rust-lifecycle-errors-hook-methods-and-stored-walks.md), #2850, #3162.

## 1. Context

A transition commits its settled status, delivers it, and then ends. A lifecycle call in
that window had a different result in each flavor:

| Flavor     | `destruct()` in the delivery of `Constructed` | `construct()` in that delivery | A call from another thread |
| ---------- | --------------------------------------------- | ------------------------------ | -------------------------- |
| C#         | refused                                       | no-op                          | refused                    |
| Python     | refused                                       | no-op                          | waits (ADR-0469)           |
| TypeScript | refused                                       | no-op                          | not possible               |
| Swift      | refused                                       | refused                        | refused                    |
| Rust       | admitted                                      | no-op                          | admitted                   |

So a thread that received `Constructed` could not know whether its next call succeeds. In
Rust, the next transition ran inside the delivery. The local `status` notification of
`Constructed` then came after the hub messages of that next transition.

## 2. Decision

The owner chose one rule for all flavors on 2026-12-25 (#3162, option A).

1. An observer of a settled status cannot start the next transition from inside the
   delivery. The call fails with the transition error. Rust returns
   `VmxError::InvalidLifecycleTransition`.
1. Chapter 02 §4 still applies: `construct()` in the delivery of `Constructed` and
   `destruct()` in the delivery of `Destructed` are no-ops. Swift follows this now.
1. In C#, Swift and Rust, a call from another thread waits until the transition has ended,
   as in Python. The state that it then finds decides it.
1. The wait is an edge of the wait-for graph. The thread that committed the status owns it.
   A wait that would close a cycle is refused with the transition error.
1. The thread that ends the transition first continues the parents that joined it, and then
   wakes the waiting calls itself. The walk of such a parent uses the status at which the
   child settled, so a waiting call that changes the child does not fail the parent.
1. While the hook or the child walk runs, a call is still refused at once (`LIFE-008`). A
   Rust `reconstruct()` of a container runs as a destruct and a construct. It now keeps other
   lifecycle calls out between the two, as the other flavors do (chapter 02 §5).
1. `LIFE-026` covers the rule in all five flavors.

## 3. Consequences

- In every flavor, a transition delivers its last status on every channel before the next
  transition starts.
- A Rust observer that destructs or reconstructs the view-model from inside the delivery gets
  an error now. It can make the call after the transition, for example through the
  foreground dispatcher.
- A Swift observer that repeats the settled operation gets no error any more.
- A C# `ConstructAsync()`, `DestructAsync()` or `ReconstructAsync()` blocks its calling thread
  for this wait, as it does for an inline hook.
- The graph sees only the waits of the library. An observer that blocks on another thread,
  such as a synchronous call to the UI thread, while that thread calls the lifecycle of the
  same view-model, hangs. `dispose()` already works this way.

## 4. Rejected alternatives

- **Admit the call in Rust and record the difference** (option B of #3162). An observer in
  Rust would still see the notifications of two transitions mixed.
- **Let the async C# methods return a task that waits.** The wait-for graph records threads
  that block, so a cycle through such a task would hang with no refusal.
