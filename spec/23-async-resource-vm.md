# 23 — `AsyncResourceVM<T>`

`AsyncResourceVM<T>` is a UI- and transport-neutral component viewmodel for one
asynchronously acquired value. It centralizes loading presentation state,
retry, cancellation, stale-result suppression, and optional value ownership.

## 1. Scope

The primitive owns one loader and at most one current operation. It exposes an
immutable state snapshot plus load, reload, refresh, ensure-loaded, cancel, and
reset intents. It composes the ordinary component hub/property-change surface and
existing command types.

It does not own routes, caches, pages, product factories, transport clients, or
child viewmodels. It does not start automatically during component construction
or stop during destruction; terminal `Dispose` controls its lifetime.

## 2. State

```
AsyncResourceStatus = Idle | Loading | Ready | Error

AsyncResourceState<T>:
    Status : AsyncResourceStatus
    Value  : T?          // present only as allowed below
    Error  : HostError?  // present only for Error
    ValueOr(fallback : T) -> T
```

The status discriminates the legal shape:

| Status    | Value                                       | Error   |
| --------- | ------------------------------------------- | ------- |
| `Idle`    | absent                                      | absent  |
| `Loading` | absent, or the retained last accepted value | absent  |
| `Ready`   | present                                     | absent  |
| `Error`   | absent, or the retained last accepted value | present |

State snapshots are immutable. `State` (`state` outside C#) is the canonical
binding property. Every effective visible transition publishes exactly one
ordinary component property-change pair for that property. There is no second
resource event or mutable status/value/error channel.

An `AsyncResourceVM` reports `Type` `Component` (chapter 01 §1.3).

`ValueOr(fallback)` returns the value when the snapshot carries one (`Ready`, or a retained value
in `Loading` or `Error`) and `fallback` otherwise. Presence follows the snapshot's shape, not the
value: a carried value that is the host's null value is returned. It is a pure function of one
snapshot and publishes nothing. C# spells it `ValueOr` and Python `value_or`. TypeScript states are
plain frozen objects, so TypeScript provides the function `asyncResourceValueOr(state, fallback)`.
Swift (`value ?? fallback`) and Rust (`value()` with `Option` methods) already decide presence by
shape and add no member.

## 3. Construction and loader mapping

Construction requires a component name, hub, dispatcher, and loader. Rust
`AsyncResourceVm::new(name, loader)` and `with_options` supply a new
`MessageHub` and the `NullDispatcher` by default; `with_services` takes them
explicitly. Retention defaults to `DiscardPrevious`; cleanup is absent by
default.

`AsyncResourceVM` is constructor-only: no flavor offers a builder or a `create` factory
(ADR-0296). The constructors are C# `new AsyncResourceVM<T>(name, loader, hub, dispatcher, hint, retention, cleanupValue)`, Python `AsyncResourceVM(name=, loader=, hub=, dispatcher=, hint=, retention=, cleanup_value=)`, TypeScript `new AsyncResourceVM<T>(options)`, and Swift
`AsyncResourceVM(name:loader:hub:dispatcher:hint:retention:cleanupValue:)`. Rust
`AsyncResourceVm::with_hint(name, hint, hub, dispatcher, loader, retention, cleanup)` sets the hint.
The seeded forms take an initial value: C# `new AsyncResourceVM<T>(name, initialValue, loader, hub, dispatcher, hint, retention, cleanupValue)`, Python with the keyword `initial_value=`, TypeScript with the option `initialValue`, Swift `AsyncResourceVM(name:initialValue:loader:hub:dispatcher:hint:retention:cleanupValue:)`, and Rust `AsyncResourceVm::with_initial_value(name, hint, hub, dispatcher, loader, initial_value, retention, cleanup)`.

| Flavor     | Loader shape                                            |
| ---------- | ------------------------------------------------------- |
| C#         | `Func<CancellationToken, Task<T>>`                      |
| Python     | `Callable[[], Awaitable[T]]`; cancel the asyncio task   |
| TypeScript | `(signal: AbortSignal) => Promise<T>`                   |
| Swift      | `() async throws -> T`; cancel the structured task      |
| Rust       | `Fn(CancellationToken) -> VmxResult<T>` on a VMx thread |

Per-flavor public names follow ADR-0006. The host error is `Exception`,
`BaseException`, `unknown`, `Error`, or `VmxError`, respectively.

**Initial value.** An initial value is absent by default. A seeded form gives the
VM an initial value `v`, and the seeded VM starts in `Ready(v)`: its state and
its stable state are `Ready(v)`. Construction calls no loader and publishes no
notification. Load is disabled, reload is enabled and cancel is disabled, so the
first new value comes from a reload. The option is named `initialValue` in C#,
Swift and TypeScript, and `initial_value` in Python and Rust. Its presence
decides seeding, not its value, so a `null`, `None` or `undefined` seed gives
`Ready` where `T` admits it (ADR-0336).

## 4. Intents and commands

```
Load / LoadAsync                 // admitted only from Idle
Reload / ReloadAsync             // admitted from Ready, Error, or Loading
Refresh / RefreshAsync           // decides from the status, per the rules below
EnsureLoaded / EnsureLoadedAsync // decides from the status, per the rules below
Cancel                           // effective only while Loading
Reset                            // effective from Loading, Ready, or Error; no command

LoadCommand    : AsyncRelayCommand
ReloadCommand  : AsyncRelayCommand
CancelCommand  : RelayCommand
```

`Refresh` and `EnsureLoaded` are intents, not commands, and no command wraps
either. Each takes the same cancellation input as `Load` in its flavor. Each
reads the status and admits its operation in one step, under the lock that
`Load` and `Reload` use, so a concurrent call cannot make a stale choice.

- `Refresh` from `Idle` starts a load, as `Load` does. From `Loading`, `Ready`,
  or `Error` it starts a reload, as `Reload` does. A reload from `Loading`
  supersedes the current operation (§6), and a reload from `Error` is a retry
  (§7).
- `EnsureLoaded` from `Idle` starts a load, as `Load` does. From `Error` it
  starts a reload, as a retry (§7). From `Loading` or `Ready` it starts nothing
  and completes at once. It does not wait for the current operation, which stays
  current.

`Reset` returns the resource to `Idle`. It advances the operation identity (§6),
cancels the current operation and both async commands, releases the accepted or
retained value through `CleanupValue` (§9), installs `Idle` as both the visible
and the stable state, and publishes one `State` property-change that also
invalidates the three command predicates. Like `Cancel`, it does not throw. If
the cleanup callback starts an operation or disposes the resource, the reset
publishes nothing further; a started operation publishes its own `State` change,
and a disposed resource publishes none (ADR-0410). A reset from `Idle` and a
reset after disposal are silent no-ops; a reset never calls the loader. `Reset`
has no command. An awaited `Load` or `Reload` that a reset supersedes completes
normally, as a stale completion (§6, §7).

The command predicates mirror intent eligibility. The existing per-command
in-flight guard still applies, so the same async command instance cannot
double-run. `Reload` called directly, or the reload command invoked while the
load command is active, MAY supersede a current load.

Every visible state transition invalidates all three command predicates through
their existing notification surfaces. Async commands pass their idiomatic
cancellation channel into the same operation core as direct calls. `Cancel`
also cancels the command-backed operation; no resource-specific cancellation
protocol is public.

Calls rejected by these predicates and all calls after disposal are silent
no-ops.

## 5. Transitions

| From      | Intent/current completion | To                                   |
| --------- | ------------------------- | ------------------------------------ |
| `Idle`    | Load                      | `Loading`                            |
| `Ready`   | Reload                    | `Loading(previous?)`                 |
| `Error`   | Reload                    | `Loading(previous?)`                 |
| `Loading` | Reload                    | `Loading(previous?)`, new operation  |
| `Loading` | current success           | `Ready(newValue)`                    |
| `Loading` | current failure           | `Error(previous?, error)`            |
| `Loading` | current cancellation      | saved stable state, or `Idle`        |
| `Loading` | Reset                     | `Idle`, new identity                 |
| `Ready`   | Reset                     | `Idle`, new identity                 |
| `Error`   | Reset                     | `Idle`, new identity                 |
| `Idle`    | Reset                     | unchanged                            |
| any       | stale completion          | unchanged                            |
| any       | Dispose                   | externally unchanged, terminal/inert |

`previous?` is present only under `RetainPrevious`. Current cancellation
covers explicit cancellation, cancellation linked from the async command, and a
current loader that ends with its flavor's native cancellation signal (§7). A
visible `Loading` to
`Loading` replacement that has the same exposed snapshot MAY remain silent; the
internal operation identity still changes and later completion admission uses
the new identity.

## 6. Latest-start-wins

Each admitted start:

1. advances a monotonic operation identity;
1. cancels the previous operation;
1. captures the stable state restored by cancellation; and
1. installs the visible `Loading` snapshot.

Only the current identity may install success, failure, or cancellation state.
An older loader that ignores cancellation MAY return, but its result cannot
mutate state, invalidate commands, publish notifications, or become current.
Identity equality, not numeric ordering, decides currency; flavors use their
normal large-integer or wrapping increment idiom.

A reset advances the identity without starting an operation, so every in-flight
completion is stale.

## 7. Failure, retry, and cancellation

A current loader failure installs `Error` and the public awaitable intent
completes normally. Fire-and-forget command execution follows the same path:
expected loader failure is represented once by resource state and MUST NOT also
appear on `AsyncRelayCommand.Errors`.

`Reload` from `Error` is retry. Current success installs `Ready` and clears the
error. A retry failure replaces the stored error.

Explicit cancellation and cancellation linked from the async command restore
the operation's saved stable state. An initial cancelled load returns to `Idle`.
A retained reload returns to the prior `Ready` or value-bearing `Error`. A
discard reload that started from a value-less `Error` returns to that `Error`
(ADR-0228). Cancellation never creates `Error` or reaches a command error
channel.

A current loader that ends with its flavor's native cancellation signal is
cancelled in the same way, even when the VM did not request the cancellation
(ADR-0199). It restores the operation's saved stable state, and the awaitable
intent completes normally. A typical source is a shared request that another
owner cancels. The native signals are:

| Flavor     | Native cancellation signal                   |
| ---------- | -------------------------------------------- |
| C#         | `OperationCanceledException`, from any token |
| Python     | `asyncio.CancelledError`                     |
| TypeScript | a rejection whose `name` is `"AbortError"`   |
| Swift      | `CancellationError`                          |
| Rust       | `Err(VmxError::Cancelled)`                   |

A timeout that the flavor reports with a timeout error is a failure and
installs `Error`. These errors are Python `TimeoutError`, TypeScript
`TimeoutError`, Swift `URLError.timedOut`, and a C# `OperationCanceledException`
whose `InnerException` is a `TimeoutException`. A timeout that the loader
implements by cancelling a token ends with the native signal. It is a
cancellation and restores the saved stable state. Any other error installs
`Error`. A superseded loader that ends with the signal is a stale completion
(§6).

## 8. Previous-value policy

`DiscardPrevious` is conservative and is the default. At reload start, the VM
relinquishes an accepted value immediately and installs value-less `Loading`.
The cancellation baseline is `Idle` after a relinquished value, and otherwise
the saved stable state, so a cancelled reload from a value-less `Error` returns
to that `Error` (ADR-0228). A later failure is value-less.

`RetainPrevious` keeps the last accepted value in `Loading` and `Error`, and
keeps its stable state as the cancellation baseline until a newer value is
accepted. Retention is presentation policy only. The loader receives no cached
value, validator, ETag, or retry count.

A construction seed is an accepted value under both policies: `DiscardPrevious`
relinquishes it at reload start, and `RetainPrevious` keeps it in `Loading` and
`Error` (ADR-0336).

## 9. Optional value ownership

An optional `CleanupValue(T)` callback defines acquisition-based ownership.
Each successful loader return transfers one ownership unit, even if two returns
are equal or reference-identical. A caller using cleanup MUST NOT transfer the
same independently owned resource twice. A seed given at construction transfers
one ownership unit when construction returns, the rules below then apply to it,
and VMx does not clean it if construction throws (ADR-0336).

Cleanup runs exactly once when an ownership unit is:

- discarded at reload start;
- replaced by a newer current success;
- produced by a stale or post-dispose success;
- released by `Reset`; or
- retained when the VM is disposed.

Without the callback VMx does not inspect or dispose `T`. Cleanup failure is
best-effort and isolated like component-owned cleanup. Stale-result cleanup is
allowed after currency is lost solely to prevent a resource leak; it cannot
publish state or invoke another resource callback.

## 10. Disposal and scheduling

`Dispose` is idempotent. Its first call invalidates the operation identity,
cancels active work and both async commands, relinquishes an accepted value,
and performs normal component teardown. Later completion may only clean its own
newly returned ownership unit; it cannot publish or call an application hook.
All commands and direct intents are inert afterward.

In C#, Python, TypeScript and Swift, transitions execute on the host async
continuation context. This primitive does not add a scheduler policy or
automatically dispatch loader work. UI adapters retain their normal host-thread
responsibilities. Rust runs the loader on a VMx worker thread; the Rust
paragraph below names its threads.

Python captures the asyncio operation loop for native task cancellation, cancellation
future completion, and late callback registration (ADR-0133). Calls already on
that loop signal directly; foreign calls enqueue to it while resource generation
invalidation remains synchronous. Stopped open loops require restart to make
progress; hosts cancel and drain before closing a loop. This implementation
mapping adds no general VM/observer thread-safety or UI scheduling guarantee.

Rust runs each load on two VMx worker threads (ADR-0140). The waiting worker
runs the load intent: `load_async`, `reload_async`, `refresh_async` and
`ensure_loaded_async` start it, and the `load` and `reload` commands use their
command worker. It publishes `Loading`, starts the loader worker, and blocks
until the loader reports or a token that it watches is cancelled. The loader
worker runs the loader and publishes the settled state: `Ready`, `Error`, or the
restored state after a loader panic or a loader that returns
`VmxError::Cancelled`. A `cancel()` or `reset()` call, or the `cancel` command,
publishes on the calling thread. Cancelling a running `load` or `reload` command
publishes the restored state on the waiting worker of that command. A superseded
load publishes nothing more. Disposal publishes no `state` change, and a result
that arrives after disposal publishes nothing.

VMx does not marshal these Rust notifications. The `state` message and the
can-execute notifications of the commands reach subscribers on the publishing
thread, and a host that needs its UI thread marshals them itself (chapter 11
§3.1).

## 11. Conformance

Chapter 12 §32 holds the `ARES` IDs. The table maps each ID to the rules of
this chapter, and chapter 12 states the behavior of each ID.

| IDs                                | Rules                                                                     |
| ---------------------------------- | ------------------------------------------------------------------------- |
| `ARES-001`                         | §2 state, §3 construction, §4 intents and commands                        |
| `ARES-002`                         | §5 transitions                                                            |
| `ARES-003`..`ARES-005`, `ARES-012` | §7 failure, retry, and cancellation                                       |
| `ARES-006`, `ARES-007`, `ARES-013` | §8 previous-value policy                                                  |
| `ARES-008`, `ARES-009`             | §6 latest-start-wins                                                      |
| `ARES-010`                         | §9 optional value ownership                                               |
| `ARES-011`                         | §10 disposal and scheduling                                               |
| `ARES-014`, `ARES-015`             | §4 intents and commands                                                   |
| `ARES-016`, `ARES-017`             | §4 reset intent, §5 transitions, §6 latest-start-wins, §9 value ownership |
| `ARES-018`, `ARES-019`             | §3 construction, §8 previous-value policy, §9 optional value ownership    |
| `ARES-020`                         | §2 value-or accessor                                                      |
| `ARES-021`                         | §4 reset intent, §6 latest-start-wins                                     |
| `ARES-022`                         | §2 state (chapter 01 §1.3, ADR-0465)                                      |
