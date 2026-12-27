# 04 — Commands

VMx commands implement an `ICommand`-style interface and use Rx for reactive
re-evaluation of `CanExecute`.

## 1. Command contract

```
ICommand:
    CanExecute() : bool
    Execute() : void
    CanExecuteChanged : event  / IObservable<Unit>
```

A parameterized variant accepts a typed parameter:

```
ICommand<T>:
    CanExecute(parameter: T) : bool
    Execute(parameter: T) : void
    CanExecuteChanged : event  / IObservable<Unit>
```

## 2. Predicate semantics

A command is built with an optional `predicate` (`() -> bool` or `(T) -> bool`):

- If `predicate` is null/absent, `CanExecute` returns `true` unconditionally.
- If `predicate` is present, `CanExecute` returns its result.
- The predicate MUST NOT raise. If it does, `CanExecute` MUST return `false`
  and MUST NOT propagate the exception to the caller (ADR-0293, `CMD-024`). A
  Swift predicate is `() -> Bool` and cannot throw.

## 3. Task semantics

A command is built with an optional `task` (`() -> void` / `Action` or `(T) -> void`):

- If `task` is null/absent, `Execute` is a no-op (returns immediately, does not raise).
- If the configured predicate returns `false`, `Execute` MUST NOT invoke the task and returns
  as a no-op. (This matches `fixtures/command-truthtable.json` row `predicate-false`.)
- If `task` is present, `Execute` invokes it.
- The task MUST NOT raise; if it does, the exception propagates to the caller of
  `Execute`. The exception is the application's responsibility, not the command's.

## 4. Triggers

A command MAY be built with one or more `triggers` (`IObservable<Unit>`). On each
emission of any trigger, the command fires `CanExecuteChanged` (the
consumer-facing event/observable). The command does not evaluate its predicate
itself; consumers re-read `CanExecute` when they receive the event.

Triggers do NOT carry data — only the fact that re-evaluation should happen. The
typical pattern: derive a trigger from the VM's messages on the hub, for example
its construction status (chapter 03 §2.2, and the sender-keyed route of chapter 03
§3.7):

```
hub.MessagesFrom(vm)
    .OfType<ConstructionStatusChangedMessage>()
    .Where(m => m.Status == ConstructionStatus.Constructed)
    .Select(_ => Unit.Default)
```

**Failing handlers (spec v3.30, ADR-0191).** `CanExecuteChanged` follows
chapter 03 §3.6. Each notification reaches every handler, even when an earlier
handler fails. A failing handler detaches neither itself nor a trigger
subscription, also for a trigger built with operators. A trigger emission is
stream-fed: its failure never reaches the trigger's publisher. A
`RaiseCanExecuteChanged` call is call-fed: C# and Python rethrow the first
failure after every handler has run. `CompositeCommand` and the command
decorators forward the event under the same rule. Rust triggers are hubs or
subscribe-only change streams (`impl Into<MessageStream>`, ADR-0399), so the
operator form does not apply to Rust. A failing observer of the start
notification does not stop the run (chapter 03 §3.6, `CMD-023`).

### 4.1 Recipe: trigger from a hub property change

A common pattern is firing `CanExecuteChanged` whenever a specific ViewModel
property changes. Use `whenPropertyChanged` (chapter 03 §7.2, ADR-0050) as the
trigger; it emits each `PropertyChangedMessage` that the given sender publishes
for the given property:

```
# C# — Triggers takes IObservable<Unit>
hub.WhenPropertyChanged(this, nameof(IsValid)).Select(_ => Unit.Default)

# Python — triggers accept Observable[object]; any emission suffices
when_property_changed(hub, self, "is_valid")

# TypeScript — triggers accept Observable<unknown>
whenPropertyChanged(hub, this, "isValid")

# Swift — triggers take AnyPublisher<Void, Never>
hub.whenPropertyChanged(self, "isValid").map { _ in () }.eraseToAnyPublisher()
```

Rust has no `whenPropertyChanged`, and a Rust trigger is a `MessageHub` or a
`MessageStream` (§4, ADR-0399). Subscribe to the hub and forward each matching
message to a trigger hub. `vm_id` is the sender id of the view-model. Keep the
returned `Subscription`: dropping it ends the forwarding.

```rust
let trigger = MessageHub::new();
let forward = trigger.clone();
let subscription = hub.subscribe(move |message| {
    if let Message::PropertyChanged(changed) = message {
        if changed.sender_id == vm_id && changed.property_name == "is_valid" {
            forward.send(message.clone());
        }
    }
});
let command = RelayCommand::builder().action(|| {}).trigger(trigger).build();
```

### 4.2 Recipe: selection-driven `CanExecute` (spec v3, ADR-0049)

A command whose `CanExecute` depends on a mutable provider — most notably one
gated on "is something currently selected" — has no way to refresh a bound
control's enabled state unless a trigger fires `CanExecuteChanged` when that
provider changes. A predicate alone is insufficient: it does not publish a
notification when its closed-over inputs change. Use a trigger when that change
already has an observable source, or the imperative raise operation in §4.3
when it does not.

The canonical case is `ModeledCrudCommands` (chapter 06 §7): its
`UpdateCurrentCommand` / `DeleteCurrentCommand` predicates read `current != null`,
so a reactive binding needs a current-changed trigger derived from the
`PropertyChangedMessage("Current")` that the owning composite sends on the hub
(chapter 06 §3). Chapter 06 §7 makes the trigger
RECOMMENDED, not required, and the helper accepts it in all five flavors. The
helper wires it as a hand-built command would:

```
# the composite's PropertyChangedMessage("Current"), projected to Unit, becomes the trigger
currentChanged = hub.WhenPropertyChanged(composite, nameof(composite.Current)).Select(_ => Unit.Default)
update = RelayCommand.Builder()
    .Task(() => update(current()))
    .Predicate(() => current() != null)
    .Triggers(currentChanged)        // ← without this, the button never refreshes
    .Build()
```

Absent the trigger, the predicate's value goes stale: the button enables on
construction (or never) and never tracks the selection. See chapter 06 §7 for
the normative `ModeledCrudCommands` contract.

### 4.3 Imperative re-evaluation notification (spec v3.6, ADR-0086)

Concrete relay commands expose an imperative escape valve for predicate inputs
that do not have an observable trigger:

| Flavor     | Method                        |
| ---------- | ----------------------------- |
| C#         | `RaiseCanExecuteChanged()`    |
| Python     | `raise_can_execute_changed()` |
| TypeScript | `raiseCanExecuteChanged()`    |
| Swift      | `raiseCanExecuteChanged()`    |
| Rust       | `raise_can_execute_changed()` |

The method is available on `RelayCommand`, its parameterized variant, and
`AsyncRelayCommand`. One call while live MUST publish exactly one notification
on the existing `CanExecuteChanged` channel. The call MUST NOT evaluate the
predicate, invoke the task, or start an async execution. Repeated calls are
additive. A call after disposal is a no-op and MUST NOT publish or raise.

For an async command, the method is valid while idle and while in flight. An
in-flight call adds exactly one notification between the already-required
execution-start and execution-completion notifications (§10.2). Trigger,
execution-state, and imperative notifications share one channel and do not
coalesce.

This operation belongs to the concrete command that owns the notification
channel. The base command interfaces/protocols, `CompositeCommand`, and command
decorators do not expose it. Composites and decorators still forward inner
notifications as specified in §8; callers needing imperative invalidation
through a decorated graph retain the owning relay reference. Rust's legacy
`trigger_can_execute_changed()` is a source-compatible alias on its synchronous
relay variants.

## 5. RelayCommand

`RelayCommand` is the concrete `ICommand` implementation, built via a fluent
immutable builder:

```
RelayCommand.Builder()
    .Task(() => ...)         // optional
    .Predicate(() => ...)    // optional
    .BlockedReason(() => ...)   // optional
    .Triggers(observable)    // optional, multiple calls allowed
    .Build()
```

`RelayCommand<T>` follows the same pattern with parameterized predicate/task.

Disposing a relay command makes it inert. After disposal:

- `CanExecute` returns `false`, even when no predicate was configured.
- `Execute` is a no-op and MUST NOT invoke the task.
- disposal remains idempotent.

This applies equally to parameterized relay commands. Disposing a live relay
command MUST send exactly one `CanExecuteChanged` notification, after the command
is inert and before its stream completes, so a bound control shows the disabled
state (spec v3.30, ADR-0311). A repeated disposal sends nothing.

### 5.1 Blocked reason (spec v3.30, ADR-0330)

Each relay and async command builder takes an optional `BlockedReason(fn)` step,
where `fn` returns application text or null: `() -> string?`, or `(T) -> string?`
for a parameterized command. The query `BlockedReason()` returns the reason; a
parameterized command's query takes the parameter too. The rules are:

1. Without a reason function, `BlockedReason()` returns null and `CanExecute` is
   unchanged.
1. `CanExecute` = not disposed, and not in flight (async), and predicate true (or
   absent), and reason function returns null. The predicate runs first; when it
   returns false, the reason function still runs for `BlockedReason()` but not for
   `CanExecute`.
1. `BlockedReason()` returns null when the command is disposed (it does not call
   the function) or in flight. Otherwise it returns the function's result.
1. A failing reason function is treated like a failing predicate (§2): `CanExecute`
   is false, `BlockedReason()` returns null, and nothing propagates. Rust and Swift
   closures follow their predicate behavior.
1. The function is evaluated on each read; nothing is cached.
1. `CanExecuteChanged` is the only notification. `RaiseCanExecuteChanged()` and
   triggers cover reason inputs.
1. Parameterized commands pass the same parameter to the reason function as to the
   predicate.
1. The text is application-supplied text or a key. Core never formats or localizes
   it (ADR-0019).

## 6. Builder semantics

- Setters return a NEW builder instance (immutability).
- `Triggers` is additive: multiple `.Triggers(obs)` calls combine all observables
  into the trigger set.
- `Build()` succeeds even with no task, no predicate, and no triggers (yielding a
  command whose `CanExecute` returns `true` and whose `Execute` is a no-op).

## 7. Fixture

`fixtures/command-truthtable.json` encodes five canonical command configurations that
`CMD-NNN` conformance tests load. Each row encodes: predicate value, task presence,
trigger behavior, expected `CanExecute` return, whether `Execute` invokes the task,
and whether `CanExecuteChanged` fires.

## 8. Decorators (spec v2.0)

Three decorator commands wrap one or more inner commands, layering additional
behavior on top. All three implement `ICommand` and may themselves be composed
arbitrarily.

A wrapper composes parameterless commands. To wrap a parameterized command,
first fix its parameter with `WithParameter` (§9.5). The C# and Python wrappers
also pass the parameter they receive to each inner command (ADR-0329).

### 8.1 `CompositeCommand`

Aggregates N inner commands. The composite's behavior:

- `CanExecute` returns `true` iff at least one inner command's `CanExecute` returns
  `true`.
- `Execute` visits the inner commands in the order the constructor received
  them, and invokes each one whose `CanExecute` currently returns `true`. Inner
  commands whose `CanExecute` returns `false` are skipped.
- `Execute` does not wait for an asynchronous child. It calls the child's
  `Execute`, which starts the child's work, and then moves on to the next child.
  The order in which asynchronous children complete is not specified (ADR-0427).
- An exception from an inner command's `Execute` propagates to the caller, and
  the later inner commands do not run (ADR-0269). A Swift `Command.execute()`
  cannot throw (ADR-0184). Disposal also ends the loop (§8.4).
- `CanExecuteChanged` fires on any inner command's `CanExecuteChanged`.
- `BlockedReason()` returns null when the composite is disposed (§8.4) or when
  `CanExecute` is true. Otherwise it returns the first non-null inner
  `BlockedReason()`, taken in constructor order, or null when no inner command
  gives one (ADR-0331). C# and Python pass the parameter to each inner command,
  as `CanExecute` does.

### 8.2 `DecoratorCommand`

Wraps a single inner command, layering pre/post actions and an extra can-execute
gate.

- `CanExecute` returns `inner.CanExecute() && (extraPredicate?.Invoke() ?? true)`.

- `Execute`:

  1. If `CanExecute` returns `false`, returns immediately (no pre/post invoked).
  1. Invokes the optional pre-execution action.
  1. Invokes `inner.Execute()`.
  1. Invokes the optional post-execution action. Once the pre-execution action has
     run, this step runs exactly once on every exit path, including when
     `inner.Execute()` throws (§8.4).

  For an asynchronous inner command, `inner.Execute()` returns once the operation
  has started, so the post-execution action runs before the operation completes.
  `DecoratorCommand` does not wait for an asynchronous inner command; bind the
  inner command's `IsExecuting` (§10.2) for busy state (ADR-0354).

- `CanExecuteChanged` fires when `inner.CanExecuteChanged` fires.

- `BlockedReason()` returns null when the decorator is disposed (§8.4). Otherwise
  it returns the inner command's `BlockedReason()`, or null when the inner command
  gives none. The extra predicate adds no reason (ADR-0331). C# and Python pass
  the parameter to the inner command, as `CanExecute` does.

### 8.3 `ConfirmationDecoratorCommand`

Wraps a single inner command, gating `Execute` on a user-confirmation delegate.

- Construction takes the inner command and a `confirm` delegate of shape
  `() -> Task<bool>` (or per-language async-Boolean equivalent).
- `CanExecute` returns `inner.CanExecute()`.
- `Execute` invokes `confirm()`. If the awaited result is `true`, calls
  `inner.Execute()`. If `false`, does nothing.
- `ExecuteAsync` awaits the confirmation and then, when the inner command is
  asynchronous, awaits the inner operation itself (§8.3.2).
- `BlockedReason()` returns null when the wrapper is disposed (§8.4). Otherwise it
  returns the inner command's `BlockedReason()`, or null when the inner command
  gives none (ADR-0331). C# and Python pass the parameter to the inner command, as
  `CanExecute` does.

Per ADR-0012, the confirmation delegate is intentionally generic — it does NOT
depend on the notification service (chapter 16). Consumers may bridge it to
`INotificationHub` via an optional helper in the notifications sub-package.

#### 8.3.1 Async gating and the `errors` channel (spec v3, ADR-0049)

The `confirm` delegate is asynchronous (`() -> Task<bool>`) while the
`ICommand.Execute` contract is synchronous and returns `void` (§1). The
synchronous `Execute` therefore realizes the confirm gate as a **fire-and-forget
continuation**: it schedules the `confirm()` → `inner.Execute()` flow and returns
immediately, before the gate has resolved. Each flavor also exposes an awaitable
`ExecuteAsync()` (`execute_async` / `executeAsync`) entry point. It awaits
`confirm()` and then invokes the inner command as §8.3.2 defines. It invokes an
asynchronous inner through its awaitable entry point and a synchronous inner
through `inner.Execute()`. The awaited call completes when that invocation
completes.

`Execute()` never invokes the inner command inside its own call (spec v3.30,
ADR-0195). This holds also when `confirm()` returns a result that is already
complete. The inner command then runs after `Execute()` returns, or on another
thread. `Execute()` MAY call `confirm()` before it returns. The awaitable
`ExecuteAsync()` path has no such rule. Chapter 11 §3.1 states the thread
that runs the confirmed inner command. In C#, it can be a thread-pool thread,
also when the caller has a `SynchronizationContext`.

Because the synchronous `Execute` has already returned, a `confirm` delegate that
rejects/raises and an `inner.Execute()` that throws have **no caller to propagate
to** — unlike the base `RelayCommand`, whose throwing task propagates to the
caller of `Execute` (§3). Such a failure MUST NOT be silently swallowed. The
decorator surfaces it on an `errors` observable instead:

- `errors` (`Errors` / `errors`) is an `Observable` that emits the exception
  raised by either the `confirm` delegate or the throwing `inner.Execute()`,
  when the failure arrives via the fire-and-forget `Execute` path.
- The awaitable `ExecuteAsync()` path keeps the ordinary throw/reject behavior —
  awaiting it propagates the failure directly, so the error is NOT additionally
  re-emitted on `errors` for callers that await.
- `errors` completes when the decorator is disposed; emitting after dispose is a
  no-op (it MUST NOT raise).

Swift `Command.execute()` cannot throw, so a Swift synchronous inner command
has no failure to surface, and the throwing-inner rule above does not apply to
Swift. The throwing-`confirm` rule does apply. An asynchronous inner reports its
own failures as §8.3.2 defines (ADR-0184).

This mirrors the `FormVM` approve-error channel (chapter 20 §8, ADR-0048): a
fire-and-forget command entry-point routes a failure that cannot propagate to a
dedicated error observable rather than discarding it.

> **Cross-flavor parity (ADR-0006/ADR-0049).** The `errors` channel is normative
> in every flavor that ships `ConfirmationDecoratorCommand` (C#, Python,
> TypeScript, Swift, Rust). Rust uses `AsyncValue<bool>` for the confirmation
> awaitable and its VMx-owned hot-stream facade for errors: `error_stream()`
> returns a `CommandErrorStream` of the original `VmxError`, and a caught panic,
> whose payload is not a clonable error, arrives as `VmxError::Other` carrying
> the panic message (ADR-0137). The decorator's `errors` channel is exercised by
> `CMDD-010`.

#### 8.3.2 Asynchronous inner commands (spec v3.29, ADR-0145)

An inner command is **asynchronous** when it offers the flavor's awaitable
execution: the async command capability (`IAsyncCommand` in C# and
TypeScript, `AsyncCommand` in Swift, an awaitable `execute_async` in Python, and
the async capability of the Rust `Command` trait), or another
`ConfirmationDecoratorCommand`. Any other inner command is synchronous.

The awaitable `ExecuteAsync()` path:

1. awaits `confirm()`; if it resolves `false`, completes without invoking the
   inner command;
1. otherwise invokes the inner command exactly once: an asynchronous inner
   through its awaitable entry point, a synchronous inner through
   `inner.Execute()`; it never calls both for one admitted call; and
1. completes when that invocation completes. For an asynchronous inner, that is
   when the inner operation finishes, not when it starts.

A failure of the inner operation propagates directly to the awaiter, unchanged.
It is not emitted on the decorator's `errors`. The inner command's own error
channel follows the inner's rules for an awaited call, so awaiting an
`AsyncRelayCommand` reports its failure only to the awaiter (§10.4).

The fire-and-forget `Execute()` path starts an asynchronous inner through the
inner's own fire-and-forget `Execute()`. The inner reports its failures on its
own error channel, so the decorator does not observe the inner operation, does
not start a second task to watch it, and does not re-emit its failures. The
decorator's `errors` carries the confirmation's failures and, for a synchronous
inner, the failure thrown by `inner.Execute()`, as §8.3.1 describes. Each
failure therefore reaches exactly one channel.

The decorator adds no admission or cancellation of its own beyond confirmation
and disposal:

- After confirmation, the inner command applies its own rules. An
  `AsyncRelayCommand` that is already executing drops the call (§10.2), and
  the awaiter completes when that dropped call returns.
- Cancelling the inner command (`Cancel`) ends the inner operation according
  to the inner's own cancellation rule, and the awaiter observes that outcome
  unchanged.
- The decorator never owns the inner command (§8.4). Disposing the decorator
  while the inner operation runs neither cancels nor disposes it, and the
  awaiter still completes when the inner operation completes. Disposal during
  a pending confirmation starts no inner work (§8.4).

A nested `ConfirmationDecoratorCommand` is asynchronous, so an outer wrapper
awaits the inner wrapper's confirmation and its inner operation.

Rust's `Command` trait gains a provided method that returns a command's
awaitable entry point when it has one. `AsyncRelayCommand` and
`ConfirmationDecoratorCommand` provide it, and the decorator uses it to detect
an asynchronous inner. Other commands keep the synchronous default. This is the
one public addition of this section.

### 8.4 Wrapper disposal (spec v3.24, ADR-0134)

Disposing a `CompositeCommand`, `DecoratorCommand`, or
`ConfirmationDecoratorCommand` makes it inert, as §5 makes a disposed relay
command inert. After disposal:

- `CanExecute` returns `false`.
- `Execute` returns without invoking an inner command, the extra predicate, a
  pre- or post-execution action, or the `confirm` delegate.
- Disposal is idempotent. It does not dispose the inner commands, which stay
  owned by their creator (ADR-0084).

Disposal can also land while the wrapper is executing: from an inner command's
predicate, the extra predicate, a pre-execution action, an earlier composite
child, a pending confirmation, or another thread. A wrapper checks for disposal
after each of those call-outs, and no inner work starts once disposal is
observed:

- A composite invokes no further child after disposal.
- A decorator does not invoke `inner.Execute()` after disposal. Once its
  pre-execution action has run, its post-execution action still runs exactly
  once on every exit path, including when disposal skips the inner command, so
  an admitted pre/post pair stays balanced (ADR-0062 §2.5). Exceptions from an
  admitted pair propagate unchanged, except that when the inner command throws and
  the post-execution action then throws, the inner command's exception propagates
  and the post-execution action's exception is discarded, as chapter 02 §7
  preserves the first failure (ADR-0354). Swift `Command.execute()` cannot throw, so
  in Swift the inner command adds no throwing exit path (ADR-0184).
- A confirmation that resolves after disposal, whether `true`, `false`, or
  faulted, invokes no inner command and emits nothing on `errors`, which
  completed at disposal (§8.3.1). An awaited `ExecuteAsync()` still propagates a
  faulted confirmation to its caller.

Where a wrapper can be executed and disposed from different threads, disposal and
the admission checks above are atomic: once `dispose()` has returned, no check
admits new inner work. Inner work admitted before disposal may still finish.
Wrappers invoke no inner command, predicate, pre- or post-execution action, or
`confirm` delegate while holding a lock.

A wrapper never sends on, completes, or disposes an inner command's change
stream. A wrapper that holds its own subscriptions to inner change streams
releases them at disposal; a wrapper that exposes a merged or delegated inner
stream leaves that stream to the inner commands. In Rust, clones of a wrapper
share its disposal state.

An undisposed wrapper does not stay reachable through its inner commands (spec
v3.30, ADR-0355). In C#, Python and TypeScript, a wrapper subscribes to its inner
change streams only while its own change stream has a subscriber, and it releases
them when its last subscriber leaves. A Swift wrapper holds its inner subscriptions
without a strong reference to itself, and a Rust wrapper releases them when its
last clone is dropped. Disposal stays the only way to make a wrapper inert and to
send its disposal notification.

Disposing a live wrapper MUST send exactly one `CanExecuteChanged`
notification to the wrapper's own subscribers (spec v3.30, ADR-0222). The
wrapper is already inert when it notifies, so a subscriber reads
`CanExecute == false` and a bound control shows the disabled state. A repeated
disposal sends nothing, and the subscribers of an inner command receive
nothing. Each wrapper therefore exposes a change stream of its own, which
relays the inner notifications. In Python and TypeScript, that stream also
passes the inner completion through, and a Rust decorator's change hub
completes when the inner hub completes. Whether the wrapper's own stream
completes at disposal is flavor-defined (`CMDD-019`).

## 9. Fluent composition (spec v2.1)

Five fluent helper methods provide ergonomic shortcuts over the decorator
constructors introduced in §8 and the relay-command builder of §5. Per ADR-0027,
these are normative API in every active flavor. All five are pure convenience —
they produce exactly the same object graph as the equivalent explicit constructor
call.

Per-flavor surface (ADR-0006): C# exposes them as static extension methods on
`ICommand`; Python as module-level functions; TypeScript as named exports;
Swift as free functions that take the command first; Rust as methods of the
`CommandExt` trait, implemented for every cloneable `Command` (ADR-0146). The
exception is `WithParameter` (§9.5), which takes a parameterized command, so its
receiver is the flavor's parameterized command type (ADR-0329).

The caller owns each wrapper that a fluent helper returns, as it owns one built with
the §8 constructor; disposing it never disposes its inner command (§8.4). The C#
helpers take an optional `track` collection that receives each wrapper they create,
so one `Dispose` call disposes a whole chain. A C# component VM passes a
`CompositeDisposable` that it registered with `Own`. `WithParameter` returns a relay
command (§9.5), which holds its trigger subscription to `cmd` until the caller
disposes it.

### 9.1 `Confirm(confirm)`

```
cmd.Confirm(confirm)
  ≡ new ConfirmationDecoratorCommand(cmd, confirm)
```

`confirm` is a delegate of shape `() -> Task<bool>` (async-Boolean per flavor).
An optional second overload accepts an `INotificationHub` and constructs the
delegate via the bridge helper in the notifications sub-package; that
overload is defined in the sub-package, not in the core commands module.
The overload is C#-only. Python, TypeScript, Swift, and Rust use explicit
composition with their notification bridge: `confirm(command, make_confirm(...))`,
`confirm(command, makeConfirm(...))`, `confirm(command, makeConfirm(...))`, and
`command.confirm(make_confirm(...))`, respectively. Python, TypeScript, and Swift
ship `confirm` as a free function that takes the command first; Rust ships it as
a method. See ADR-0009
§"Fluent `Confirm` overload with `INotificationHub`".

**Dialog-service form (ADR-0029, chapter 19 §8, `DIA-008`).** Four flavors
also ship a helper that builds the delegate from a dialog service. It is
equivalent to `cmd.Confirm(() => dialogService.Confirm(prompt))`: C#
`cmd.Confirm(dialogService, prompt)`, an overload of `Confirm`; Python
`confirm_with_dialog_service(command, dialog_service, prompt)`; TypeScript
`confirmWithDialogService(command, dialogService, prompt)`; Swift
`confirmWithDialogService(command, dialog, prompt)`. Rust has none: write
`command.confirm(move || service.confirm(prompt, None))`.

### 9.2 `PrecedeWith(other)`

```
cmd.PrecedeWith(other)
  ≡ new CompositeCommand(other, cmd)
```

`other` executes first; `cmd` executes second.

### 9.3 `SucceedWith(other)`

```
cmd.SucceedWith(other)
  ≡ new CompositeCommand(cmd, other)
```

`cmd` executes first; `other` executes second.

In §9.2 and §9.3, "first" and "second" are invocation order (§8.1). To run
asynchronous commands one after another, each starting when the previous one has
completed, await each command's `ExecuteAsync` inside one asynchronous command
(ADR-0427).

### 9.4 `WrapWith(predicate?, pre?, post?)`

```
cmd.WrapWith(predicate, pre, post)
  ≡ new DecoratorCommand(cmd, pre, post, predicate)
```

The shipped C# / Python `DecoratorCommand` constructor takes
`(inner, preExecute, postExecute, extraPredicate)`. Swift takes the same order
as labeled arguments (`DecoratorCommand(inner, preExecute:, postExecute:, extraPredicate:)`). TypeScript takes `(inner, options)`, where the options
object has the optional `preExecute`, `postExecute`, and `extraPredicate`
fields. Rust takes `DecoratorCommand::new(inner, predicate, pre, post)`, with
each hook an `Option`. The fluent extension keeps the user-facing
predicate-first ordering for ergonomic reasons and maps to the constructor's
argument positions.

All three arguments are optional/nullable. Passing all defaults is valid and
yields a semantically transparent decorator (no extra gate, no pre/post hooks).

### 9.5 `WithParameter(source)` (spec v3.30, ADR-0329)

```
cmd.WithParameter(source)
  ≡ RelayCommand.Builder()
        .Predicate(() => cmd.CanExecute(source()))
        .Task(() => cmd.Execute(source()))
        .Triggers(cmd.CanExecuteChanged)
        .Build()
```

`cmd` is a parameterized command and `source` a delegate of shape `() -> T`.
The result is a parameterless relay command (§5) that reads `source()` on each
`CanExecute` and `Execute`; a failing `source` is a failing predicate (§2). A
change of the source's value is not observed: raise on `cmd` (§4.3). Disposing
the result does not dispose `cmd` (ADR-0084).

## 10. Async command cancellation (spec v3, ADR-0056)

The base `RelayCommand` task (§3) is synchronous and uncancellable. A
long-running async task therefore had **no cancellation channel**, even though
`IDialogService` already defines one (chapter 19 §7, `DIA-007`). Spec v3 adds an
**async, cancellable command** so an in-flight operation can be cancelled, with
semantics aligned to the dialog cancellation contract.

### 10.1 Contract

```
IAsyncCommand : ICommand
    IsExecuting : bool
    ExecuteAsync(parameter?, cancellation?) : Task / awaitable
    Cancel() : void

AsyncRelayCommand : IAsyncCommand
    WhenIdleAsync() : Task / awaitable    # when_idle, whenIdle; the class only (§10.7)
```

`AsyncRelayCommand` is the concrete implementation, built via the same immutable
fluent builder pattern as `RelayCommand` (§5/§6):

```
AsyncRelayCommand.Builder()
    .Task(token => ...)      // a cancellable async task
    .Predicate(() => ...)    // optional
    .Triggers(observable)    // optional, multiple calls allowed
    .ThrowOnCancel()         // optional, opt into the throwing mode (§10.3)
    .Build()
```

The task receives a **cancellation channel** appropriate to the flavor (chapter
11): a `CancellationToken` (C#), idiomatic asyncio task cancellation — a
`CancelledError` raised at the next await point — (Python), an `AbortSignal`
(TypeScript), Swift `Task` cancellation, or a cooperative VMx
`CancellationToken` (Rust). The channel is linked to both `Cancel()` and any
cancellation token supplied to `ExecuteAsync` where the flavor has an explicit
caller-supplied token.

`AsyncRelayCommand` has no typed-parameter variant. Its task receives only the
cancellation channel, and a parameter passed to `Execute`, `ExecuteAsync` or
`BlockedReason` (§5.1) is ignored, as `RelayCommand` ignores it (§3). C# and
Python keep the parameter on these entry points for the host command interface
and so that wrappers such as `ConfirmationDecoratorCommand` (§8.3) can forward
it; TypeScript, Swift and Rust omit it. An async action that needs an argument
reads it from view-model state, or each item view-model owns its own
`AsyncRelayCommand`, which also gives each item its own in-flight gate
(ADR-0416).

### 10.2 In-flight state and `CanExecute`

- While an execution is in flight, `CanExecute` returns `false`. The command
  therefore **cannot double-run**: a second `Execute`/`ExecuteAsync` while one is
  pending is gated out and returns as a no-op (§3).
- `BlockedReason()` returns null while an execution is in flight (§5.1).
- An execution stays in flight until its body has ended, whatever requested the
  cancellation: `Cancel()`, disposal, or a cancellation from outside the command
  (§10.3). The awaiter of an externally cancelled `ExecuteAsync` receives the
  cancellation after the body has ended, and a further cancellation request while
  it waits is forwarded to the body (ADR-0267).
- `CanExecuteChanged` fires when the in-flight state flips — once when execution
  starts and once when it completes (whether by success, cancellation, or fault) —
  so a bound control's enabled state tracks the in-flight state.
- `IsExecuting` exposes the in-flight flag for direct binding.
- The completion `CanExecuteChanged` runs where the task completes. The
  command does not marshal it to the caller's thread (chapter 11 §3.1).
- Disposing a live `AsyncRelayCommand`, idle or in flight, MUST send exactly
  one `CanExecuteChanged` notification after the command is inert and before
  its streams complete (spec v3.30, ADR-0311). The completion notification of a
  run cancelled by the disposal is not sent. A repeated disposal sends nothing.

### 10.3 Cancellation is non-throwing by default

`Cancel()` requests cancellation of the in-flight task. By default this is
**non-throwing to the caller**, matching `IDialogService` cancellation
(`DIA-007`, chapter 19 §7): the awaited `ExecuteAsync` **completes normally** on
cancel rather than surfacing an `OperationCanceledException` (C#) /
`asyncio.CancelledError` (Python) / `AbortError` (TypeScript) /
`CancellationError` (Swift) / `Err(VmxError::Cancelled)` (Rust). After a cancel the command returns to a
non-executing state (`IsExecuting == false`, `CanExecute == true` once any
predicate again permits it).

A consumer MAY opt into a **throwing mode** with the builder's `ThrowOnCancel()`
(`throw_on_cancel` in Python and Rust, `throwOnCancel` in TypeScript and Swift;
ADR-0293):
when enabled, a cancelled `ExecuteAsync` surfaces the flavor's cancellation
exception to the awaiter instead of completing normally. This mirrors the
`DIA-007` opt-in clause: non-throwing is the default, throwing is explicitly
requested. Either way, the command still returns to the non-executing state.

A cancellation requested through the command's own channel is the only failure
swallowed by the default mode. An **externally-originated** cancellation (e.g. the
host event loop tearing down the `ExecuteAsync` call itself) is re-raised so the
flavor's cancellation semantics are preserved.

### 10.4 Task faults vs cancellation

A task that faults for a non-cancellation reason is **not** swallowed:

- Awaiting `ExecuteAsync` propagates the fault directly to the awaiter (parity
  with `RelayCommand`'s throwing task, §3).
- The synchronous fire-and-forget `Execute` (§3) — which has already returned and
  has no caller to propagate to — routes the fault to an **`errors`** observable
  (`Errors` / `errors`) instead of discarding it (an unobserved faulted task /
  unhandled rejection). Cancellations never reach this channel. `errors` completes
  on dispose. This mirrors the `ConfirmationDecoratorCommand` error channel (§8.3.1,
  ADR-0049) and the `FormVM` approve channel (chapter 20 §8, ADR-0048).
- On the fire-and-forget path, the completion comes first (spec v3.30,
  ADR-0195). The command clears its in-flight state and raises the completion
  `CanExecuteChanged` (§10.2). Only then does it emit the fault on `errors`.
  An `errors` subscriber therefore reads `IsExecuting == false`, and its
  `Execute` call can start a new execution.

### 10.5 Cross-flavor parity (ADR-0006 / ADR-0056)

`AsyncRelayCommand` is normative in C#, Python, TypeScript, Swift, and Rust;
the cancellation channel is the idiomatic primitive per flavor
(`CancellationToken` / asyncio cancellation / `AbortSignal` / Swift `Task`
cancellation / VMx Rust `CancellationToken`) and the conceptual shape is
identical. The contract of §10.1 is a public type in C# and TypeScript
(`IAsyncCommand`) and in Swift (`AsyncCommand`). Python and Rust have no public
contract type: the concrete `AsyncRelayCommand` has the three members, and
§8.3.2 states how each flavor detects an async command (ADR-0467). Swift's
implementation uses Swift structured concurrency for the cancellable body and
Combine for the `canExecuteChanged` / `errors` channels (ADR-0076).

### 10.6 Disposal of an in-flight command

Disposing an `AsyncRelayCommand` while an execution is in flight requests the
cancellation of that execution once, through the command's own cancellation
channel, as `Cancel()` does (§10.3). A second disposal has no effect. §10.2
states the disposal notification and when the run leaves the in-flight state,
and §10.7 the wait for its end.

- The awaited `ExecuteAsync` settles when the body ends, as it does after
  `Cancel()` (§10.3). A run that ends by the cancellation completes normally by
  default and surfaces the flavor's cancellation error in the throwing mode. In
  Rust, `join()` on the handle that `execute_async` returns then gives
  `Ok(Ok(()))` by default and `Ok(Err(VmxError::Cancelled))` in the throwing
  mode.
- After disposal the command is inert, as §5 states for `RelayCommand`:
  `CanExecute` returns `false`, and a later `Execute` or `ExecuteAsync` does not
  start the task. `IsExecuting` becomes `false` when the body of the cancelled
  run ends.
- Disposal completes `errors` once (§10.4). A later fault of a run that
  `Execute` started is therefore not delivered.
- In Python, each request raises `CancelledError` in the body again. A disposal
  that follows an unfinished `cancel()` can therefore interrupt the body's
  cleanup. In the other flavors a second request changes nothing.

### 10.7 Waiting for settlement (spec v3.30, ADR-0468)

`AsyncRelayCommand` has one awaitable that waits for the end of a run:

| Flavor     | Member                          |
| ---------- | ------------------------------- |
| C#         | `Task WhenIdleAsync()`          |
| Python     | `async def when_idle() -> None` |
| TypeScript | `whenIdle(): Promise<void>`     |
| Swift      | `func whenIdle() async`         |
| Rust       | `when_idle() -> AsyncValue<()>` |

A run has **settled** when its body has ended, the in-flight state is clear
(§10.2) and every subscriber has received the completion `CanExecuteChanged`. A
run cancelled by the disposal sends no completion notification (§10.2), so it has
settled when the in-flight state is clear. A command is **idle** when the run that
it admitted last has settled, or when it has admitted none.

1. **Settlement.** The awaitable MUST complete after the run has settled, and not
   before. A failing `CanExecuteChanged` subscriber does not prevent it. In Rust,
   the hub can queue the completion message for a thread that already waits for the
   run (chapter 03 §4.1). The wait can then complete before that thread delivers it.
1. **Idle.** On an idle command the awaitable completes at once. A wait never
   raises a notification.
1. **Which run.** A wait covers the run that was admitted last before the wait
   starts. A run admitted later is not waited for, also when a subscriber of the
   completion notification starts it. The command can therefore be executing again
   when the wait completes. In C#, TypeScript and Rust the wait starts at the call.
   In Python and Swift the member is an async function, and the wait starts when
   that function begins to run.
1. **No failure.** The awaitable MUST NOT raise or reject for the run. A body fault
   keeps its routes (§10.4), and a cancellation keeps its rules (§10.3). A fault
   that `Execute` routes to `errors` can arrive after the wait has completed, so a
   caller that disposes the command at once can lose it. A caller that needs the
   fault awaits `ExecuteAsync`.
1. **Ignored cancellation.** A body that ignores the cancellation is waited for
   until it ends. In Python, a run whose event loop closes before its body has
   ended never settles, and `is_executing` stays true.
1. **Disposal.** Disposal stays synchronous and does not wait (§10.6). After it, a
   wait for the run that is still in flight completes when that run settles.
1. **Cancel and wait** is `Cancel()` followed by the wait. No member combines them.
1. **Waiters.** Any number of callers can wait, and no waiter affects the run or
   another waiter. In Python, cancelling the awaiting task ends only its own wait.
   In Swift, a cancelled waiting task keeps waiting, as it does for `Task.value`. In
   Rust each call returns a handle of its own. A `map` or `and_then` continuation
   that was added before its handle resolved runs on the thread that ends the run, after
   every handle has resolved and after a fault has reached the error stream. It MUST NOT
   block, because the next continuation and the `JoinHandle` of `execute_async` wait for
   it. An `error_stream` subscriber runs on that thread too, before the continuations, so
   it MUST NOT block on a handle that `map` or `and_then` made. A continuation that is
   added later runs at once on the calling thread.
1. **No self-wait.** The body of a run MUST NOT await the settlement of that run,
   and a `CanExecuteChanged` subscriber MUST NOT block its thread on it. The run
   cannot settle before both have returned.
1. **Class only.** `IAsyncCommand` (C#, TypeScript) and `AsyncCommand` (Swift) do
   not have the member, because a new required member would break their other
   implementers.

## 11. Conformance

Chapter 12 §6 holds the `CMD` IDs, §18 the `CMDD` IDs, and §30 the `DISP` IDs.
The table maps each ID to the rules of this chapter, and chapter 12 states the
behavior of each ID.

| IDs                                            | Rules                                                             |
| ---------------------------------------------- | ----------------------------------------------------------------- |
| `CMD-001`..`CMD-003`                           | §1 command contract, §2 predicate semantics                       |
| `CMD-004`                                      | §4 triggers                                                       |
| `CMD-005`                                      | §5 `RelayCommand<T>`                                              |
| `CMD-006`                                      | §3 task semantics                                                 |
| `CMD-007`                                      | §7 fixture (`fixtures/command-truthtable.json`)                   |
| `CMD-008`..`CMD-011`                           | §9 fluent composition                                             |
| `CMD-012`                                      | §10 async command cancellation (ADR-0056)                         |
| `CMD-013`                                      | §5 relay command disposal (ADR-0068)                              |
| `CMD-014`..`CMD-019`                           | §4.3 imperative re-evaluation (ADR-0086)                          |
| `CMD-020`                                      | §10.4 task faults (ADR-0195)                                      |
| `CMD-021`                                      | §4 failing `CanExecuteChanged` handlers (ADR-0191)                |
| `CMD-022`                                      | §10.2 in-flight state until the body ends (ADR-0267)              |
| `CMD-023`                                      | §10.2 a failing start observer does not cancel the run (ADR-0276) |
| `CMD-024`                                      | §2 raising predicate (ADR-0293)                                   |
| `CMD-025`                                      | §5 and §10.2 disposal notification (ADR-0311)                     |
| `CMD-026`                                      | §9.5 `WithParameter` (ADR-0329)                                   |
| `CMD-027`, `CMD-028`                           | §5.1 blocked reason (ADR-0330)                                    |
| `CMD-029`, `CMD-030`                           | §10.7 waiting for settlement (ADR-0468)                           |
| `CMDD-001`..`CMDD-003`, `CMDD-020`             | §8.1 `CompositeCommand` (ADR-0269)                                |
| `CMDD-004`..`CMDD-006`                         | §8.2 `DecoratorCommand`                                           |
| `CMDD-007`..`CMDD-009`                         | §8.3 `ConfirmationDecoratorCommand`                               |
| `CMDD-010`, `CMDD-018`                         | §8.3.1 async gating and the `errors` channel (ADR-0049, ADR-0195) |
| `CMDD-011`..`CMDD-013`, `CMDD-019`, `CMDD-023` | §8.4 wrapper disposal (ADR-0134, ADR-0222, ADR-0354)              |
| `CMDD-014`..`CMDD-017`                         | §8.3.2 asynchronous inner commands (ADR-0145)                     |
| `CMDD-021`, `CMDD-022`                         | §8.1 to §8.3 blocked reason (ADR-0331)                            |
| `DISP-002`                                     | §10.6 disposal of an in-flight async command (ADR-0084)           |
