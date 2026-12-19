# ADR 0385 — Python host-loop ownership: borrowed loops, the shared fallback loop's lifetime, and thread-free hosts

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0133](0133-python-async-resource-operation-loop-ownership.md), #402, #574, #323.

## 1. Context

VMx Python has one borrowed-loop API, `RxDispatcher.asyncio(loop)`. A private shared event loop, run
by the daemon thread `vmx-asyncio-runner`, serves three fire-and-forget entry points when no loop runs:
`AsyncRelayCommand.execute()`, `ConfirmationDecoratorCommand.execute()` and `FormVM.approve_command`.
A thread-free host, such as Blender, therefore gets a thread from a synchronous command call with no
documented way out. The only borrowed-loop setup in the repository is one line in the NiceGUI host, and
the other Python hosts use `RxDispatcher.immediate()`. A managed loop would make VMx own start, stop, drain
and thread handoff, which ADR-0133 and the services page leave to the host. The issue asked for borrowed-loop
and managed-loop helpers.

## 2. Decision

1. VMx adds no managed-loop helper, no new borrowed-loop helper and no host-framework extra. `RxDispatcher.asyncio(loop)` is the borrowed-loop API: VMx never runs or closes a loop passed to it. `RxDispatcher.asyncio()` with no argument stays supported under its documented rule that the caller drives and closes the loop it creates.
1. The shared fallback loop keeps its current lifetime. VMx starts it, as daemon thread `vmx-asyncio-runner`, on the first fire-and-forget call made with no running loop. It lives for the rest of the process. Neither VMx nor the application stops or closes it. Work still pending on it when the interpreter exits is dropped. This is the lifetime that #574 exports; #574 does not change it.
1. A host that forbids worker threads (for example Blender) does not call `AsyncRelayCommand.execute()`, `ConfirmationDecoratorCommand.execute()` or `FormVM.approve_command.execute()` without a running loop. It awaits `execute_async()`, `approve_async()`, or `AsyncResourceVM.load()` / `reload()` on an event loop that it creates, steps from its own timer, and closes. VMx adds no per-object loop argument.
1. The question reopens when (a) a real host must bind the synchronous `execute()` and cannot run or step a loop, which would justify a per-object loop argument, or (b) two real hosts show a measured setup reduction from a managed-loop helper.

## 3. Consequences

- No API or dependency change. The public surface and the API baseline stay as they are.
- #574 exports the shared loop with the lifetime of rule 2, and it amends ADR-0133 §4 in its own ADR.
- The services page gains §6.6.9.2, the host-stepped-loop recipe, which a checked test pins.

## 4. Rejected alternatives

- A managed-loop helper: no host measured a need, and it duplicates host lifecycle code.
- A `loop=` argument on the three entry points: new public API on three types for a case the awaitable forms cover.
- A Python `ManualDispatcher`: the command fallback bypasses the dispatcher, so it would not keep the work off the thread (#367 covers test dispatchers).
- Closing the shared loop at interpreter exit: it changes every current caller with no reported failure; work that must finish uses the awaitable forms.
