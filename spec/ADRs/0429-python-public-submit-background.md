# ADR 0429 — Python exports `submit_background` for the shared background loop

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change; Python only)
- **Amends:** [ADR-0133](0133-python-async-resource-operation-loop-ownership.md)
  §4. Related: [ADR-0385](0385-python-host-loop-ownership.md), #574, #402, #1857.

## 1. Context

In Python, async commands run on asyncio. When a synchronous call has no running event
loop, VMx sends its coroutine to one process-wide event loop. The private module
`vmx/_asyncio_runner.py` owns that loop. It starts the daemon thread
`vmx-asyncio-runner` on first use, runs the loop with `run_forever()`, and never closes
it.

The function `submit_background(coroutine)` in the same module schedules a coroutine on
that loop and returns a `concurrent.futures.Future`. `AsyncRelayCommand`,
`ConfirmationDecoratorCommand` and `FormVM` call it. It was private, and ADR-0133 §4 says
that the operation-loop work "adds no public API".

Application code has the same need: it starts a load from a synchronous callback and must
await or cancel it later. A command cannot give it the `Future`, because `Execute()`
returns nothing (chapter 04 §1). Such an application had to import the private module or
run a second loop that never closes. One application did the second.

ADR-0385 rule 2 records the lifetime of the shared loop and leaves the export to #574.
The other four flavors use the facility of their platform: C# the task scheduler,
TypeScript the event loop, Swift `Task {}`, and Rust a worker thread. The export is
therefore a Python idiom (ADR-0006).

## 2. Decision

VMx exports the existing function as `vmx.submit_background` and
`vmx.services.submit_background`. Its name, its behavior and the lifetime of the loop do
not change. The definition stays in `vmx/_asyncio_runner.py`. Both public names are the
same function object, and the three VMx callers keep calling it.

The docstring states the contract:

1. **Loop.** The coroutine always runs on the shared loop, on the thread
   `vmx-asyncio-runner`, also when the calling thread runs an event loop. The call
   returns at once.
1. **Lifetime.** VMx starts the loop on first use. It lives for the rest of the process.
   Neither VMx nor the application stops or closes it, and work still pending on it when
   the interpreter exits is dropped (ADR-0385).
1. **Result.** The `Future` carries the result, the exception or the cancellation.
   `Future.cancel()` cancels the task on the loop. VMx does not deliver the result to a
   UI thread.
1. **Deadlock.** Code on the `vmx-asyncio-runner` thread never calls `Future.result()`,
   because the loop would wait for itself. It awaits `asyncio.wrap_future(future)`
   instead.

## 3. Consequences

- The words "adds no public API" in ADR-0133 §4 no longer hold for this one function.
  The rest of that section stays in force.
- There is no new thread, loop or lifetime. An application call can now be the first use
  that starts the thread, also from inside a running loop. A host that forbids worker
  threads (ADR-0385 rule 3) therefore does not call `submit_background`.
- `submit_background` joins the public API baseline of the Python flavor. A change to its
  signature or its contract follows the SemVer policy.
- No spec chapter changes, and no conformance ID is added. The other flavors do not
  change.

## 4. Rejected alternatives

- A helper that uses the caller's running loop when there is one: it returns an
  `asyncio.Task` on one path and a `Future` on the other. Code on a running loop calls
  `loop.create_task(coroutine)`, as the services page says.
- Moving the definition to a public module that the commands import: it gives the same
  public names and makes the command modules depend on `vmx.services`. An early prototype
  also failed with a circular import through `message_hub` and `components.base`. The
  current source no longer has that cycle, but the re-export needs no new import path.
- A close or shutdown function: ADR-0385 keeps the process lifetime.
- A loop or executor argument: ADR-0385 rejects a per-object loop argument.
- Exporting `post_to_loop` or `ScheduledRun`: no consumer needs them, so they stay
  private.
