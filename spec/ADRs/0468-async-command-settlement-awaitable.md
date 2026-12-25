# ADR 0468 — A wait-only settlement awaitable on `AsyncRelayCommand`

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 04 §10.1, §10.7 and §11; chapter 12 `CMD-029`, `CMD-030`)
- **Extends:** [ADR-0056](0056-v3-async-command-cancellation.md). Related:
  [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0267](0267-async-command-stays-in-flight-until-its-body-ends.md),
  [ADR-0311](0311-every-concrete-command-notifies-once-at-disposal.md),
  [ADR-0419](0419-no-vmx-drain-before-dispose.md), #1616, #1617, #1618.

## 1. Context

`Cancel()` on an `AsyncRelayCommand` is a request. It returns at once, and the body can still
run its cleanup. Only the caller of `ExecuteAsync` has something to await. `Execute`, the call
that a bound control makes, returns nothing. A caller that must wait for such a run before it
restarts or disposes the command had to poll `IsExecuting`. aws-tui does this in Python with
`asyncio.sleep(0)`, and so depends on loop-turn timing that the spec does not fix.

ADR-0419 declined a drain on view-models. It left the wait for a command run to #1617.

## 2. Decision

`AsyncRelayCommand` gets one member that waits and requests nothing: `WhenIdleAsync()` in C#,
`when_idle()` in Python and Rust, and `whenIdle()` in TypeScript and Swift.
[Chapter 04 §10.7](../04-commands.md) states its rules. The main ones are:

1. It completes after the body has ended, the in-flight state is clear and the completion
   `CanExecuteChanged` was delivered. On an idle command it completes at once.
1. It covers the run that was admitted last before the wait starts, and no later run.
1. It never fails. A fault and a cancellation keep the routes that they have.
1. Disposal stays synchronous. A wait after disposal covers the run that is still in flight.
1. Cancel and wait is `Cancel()` followed by the wait.
1. The member is on the class, not on `IAsyncCommand` or `AsyncCommand`.

Some cases were open. Probes in each flavor led to these rules:

1. **Each run has its own settlement.** A subscriber of the completion notification can start
   the next run. With one shared signal, the end of the first run would then release the
   waiters of the second one, or never release its own.
1. **A call from the completion notification waits.** `IsExecuting` is already false there,
   but other subscribers have not been notified yet.
1. **A self-wait is forbidden, not detected.** A body that awaits its own settlement cannot
   end. Detection would need task-local state in every flavor. In Python, `cancel()` ends such
   a body, because it raises in the body's await.
1. **Waiters are independent.** A cancelled Python waiter leaves the run and the other waiters
   alone, and each waiter is woken on its own event loop. Each Rust call returns a new handle,
   because `AsyncValue::resolve` is public and a shared handle would let one caller release the
   others.
1. **A Rust continuation must not block.** `AsyncValue` runs a `map` or `and_then`
   continuation on the thread that resolves the handle, here the worker of the run. The worker
   first resolves every handle and reports the result, and only then runs the continuations.
   The `JoinHandle` of `execute_async` still waits for them, because a thread can hand over its
   result only when it ends. A continuation that is added after its handle has resolved runs at
   once on the calling thread.
1. **A cancelled Swift waiter keeps waiting.** The function cannot throw, so an early return
   would look like a settlement. `Task.value` behaves the same way.
1. **The `errors` emission is not part of the settlement.** §10.4 puts it after the completion.

## 3. Consequences

- `CMD-029` and `CMD-030` check the wait in every flavor.
- `Cancel()`, `Dispose()`, `Execute` and `ExecuteAsync` behave as before.
- A caller that disposes the command directly after the wait can lose a fault that `Execute`
  routes to `errors`. A caller that needs the fault awaits `ExecuteAsync`.
- The command can be executing again when the wait completes. A caller that must not see a new
  run stops the source of new runs first, or disposes the command.
- Each run costs one more small object.

## 4. Rejected alternatives

- **A combined `cancel_async()`.** It gives two ways to cancel, and a caller can call both
  members.
- **A member on the interface.** It breaks every other implementer of `IAsyncCommand` and
  `AsyncCommand`.
- **Rethrow the fault of the body.** One fault would have two routes.
- **Wait for the `errors` emission too.** It moves the settlement of an `Execute` run to another
  place than that of an `ExecuteAsync` run, in five flavors, and an `errors` subscriber could
  then wait for itself.
- **Wait until no run at all is in flight.** A trigger or a subscriber that restarts the command
  could then keep a shutdown waiting forever.
