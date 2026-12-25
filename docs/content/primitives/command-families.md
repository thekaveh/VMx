# 6.3. Command Families

## 6.3.1. When To Use It

Use the command family when behavior should be executable, bindable, and
reactively re-evaluated without baking that behavior into the VM hierarchy
itself.

Start with `RelayCommand`; add composition or confirmation only when the
workflow needs it.

<img src="../../assets/diagrams/commands-capabilities.svg" alt="Commands And Capabilities Map" class="vmx-diagram" />

<p>
  <a href="../../assets/diagrams/commands-capabilities.html">HTML</a>
  &middot;
  <a href="../../assets/diagrams/commands-capabilities.svg">SVG</a>
  &middot;
  <a href="../../assets/diagrams/commands-capabilities.png">PNG</a>
</p>

## 6.3.2. Shape And Ownership

The shipped command surface breaks down into a few layers:

- `RelayCommand`, parameterized `RelayCommand<T>` (`RelayCommandOf` in Python,
  TypeScript, Swift and Rust), and `AsyncRelayCommand`
- decorators: `CompositeCommand`, `DecoratorCommand`,
  `ConfirmationDecoratorCommand`
- fluent helpers: `Confirm`, `PrecedeWith`, `SucceedWith`, `WrapWith`
- `ModeledCrudCommands` for selection-driven create/update/delete bundles

Commands own their predicates, tasks, trigger subscriptions, and disposal
inertness. They do not own VM lifecycle.

The fluent helpers apply to any command, so each one's result chains further.

The caller owns each wrapper that a fluent helper returns. Disposing a wrapper makes it
inert and never disposes its inner command. A wrapper attaches to its inner command only
while it is observed, so an undisposed wrapper is collectable. To dispose a whole chain
at once, pass a `track` collection that the component owns, such as a
`CompositeDisposable` registered with `Own`:

```csharp
var chain = Own(new CompositeDisposable());
DeleteCommand = delete.Confirm(confirm, chain).SucceedWith(refresh, chain);
```

`AsyncRelayCommand` is also a base command in every flavor. C# and TypeScript
type it as `IAsyncCommand : ICommand`, Swift as `AsyncCommand: Command`; in
Python and Rust it is a concrete command class. It can be stored wherever a
command is expected and wrapped by the composite and decorator commands. Through
that base surface, `Execute` starts fire-and-forget execution without waiting for
the async body. Failures surface on the command's error channel.

## 6.3.3. Lifecycle And Messaging

Commands become interesting when triggers are involved:

- predicates are pure gates for `CanExecute`
- tasks run only when predicates allow execution
- trigger emissions raise `CanExecuteChanged`, so bindings re-read `CanExecute`
- imperative raise methods notify bindings when a predicate depends on
  non-observable host state
- disposed commands, including composite, decorator, and confirmation wrappers,
  become inert and report `CanExecute == false`
- fire-and-forget confirmation flows surface asynchronous failures on an error
  observable instead of swallowing them

When a confirmation wraps an async command, awaiting its `ExecuteAsync`
completes when the inner operation completes, and the inner failure reaches the
awaiter. The fire-and-forget `Execute` starts the inner through the inner's own
`Execute`, so inner failures stay on the inner command's error channel; the
confirmation's `errors` carries only confirmation failures and synchronous inner
failures (ADR-0145).

Repeated command disposal, including during an in-flight async operation,
follows the [Disposal Contract](disposal-contract.md): cancellation and terminal
completion occur at most once.

A disposed wrapper also admits no inner work that has not started yet. A
composite runs no later child after one of its children disposes it. A
decorator disposed by its predicate or pre-action skips the inner command, but
once the pre-action has run, its post-action still runs exactly once. When both
the inner command and the post-action fail, the inner failure reaches the caller.
A confirmation that resolves after disposal, whether it confirms, declines, or
fails, runs nothing and emits nothing on `errors`. Wrappers never dispose their
inner commands, which stay owned by their creator (ADR-0134).

Disposing a live wrapper notifies its own `CanExecuteChanged` subscribers
exactly once, so a bound control re-reads `CanExecute` and shows the disabled
state. A repeated disposal and the inner command's subscribers get nothing
(ADR-0222).

## 6.3.4. Cross-Language Surface

Representative naming differences:

| Concept               | C#                                         | Python                             | TypeScript                      | Swift                           | Rust                              |
| --------------------- | ------------------------------------------ | ---------------------------------- | ------------------------------- | ------------------------------- | --------------------------------- |
| Builder entry         | `RelayCommand.Builder()`                   | `RelayCommand.builder()`           | `RelayCommand.builder()`        | `RelayCommand.builder()`        | `RelayCommand::builder()`         |
| Parameterized command | `RelayCommand<T>`                          | `RelayCommandOf[T]`                | `RelayCommandOf<T>`             | `RelayCommandOf<T>`             | `RelayCommandOf<T>`               |
| Parameterized builder | `RelayCommand<T>.Builder()`                | `RelayCommandOf.builder()`         | `RelayCommandOf.builder<T>()`   | `RelayCommandOf<T>.builder()`   | `RelayCommandOf::<T>::builder()`  |
| Trigger setter        | `Triggers(...)`                            | `triggers(...)`                    | `triggers(...)`                 | `triggers(...)`                 | `trigger(...)`                    |
| Filtered trigger | `Triggers(hub.Messages.Where(...).Select(_ => Unit.Default))` | `triggers(hub.messages.pipe(ops.filter(...)))` | `triggers(hub.messages.pipe(filter(...)))` | `triggers(hub.messages.filter(...).map { _ in () }.eraseToAnyPublisher())` | `trigger_when(hub, filter)` |
| Imperative raise      | `RaiseCanExecuteChanged()`                 | `raise_can_execute_changed()`      | `raiseCanExecuteChanged()`      | `raiseCanExecuteChanged()`      | `raise_can_execute_changed()`     |
| Confirm helper        | extension `Confirm(...)`                   | `confirm(...)` helper              | `confirm(...)` helper           | `confirm(...)` helper           | `confirm(...)`                    |
| Dialog confirm helper | extension `Confirm(dialogService, prompt)` | `confirm_with_dialog_service(...)` | `confirmWithDialogService(...)` | `confirmWithDialogService(...)` | Rust has no dialog-service helper |
| Fix a parameter       | extension `WithParameter(...)`             | `with_parameter(...)` helper       | `withParameter(...)` helper     | `withParameter(...)` helper     | `with_parameter(...)` method      |

### 6.3.4.1. Rust Notes

In Rust, the fluent helpers come from the `CommandExt` trait
(`use vmx::CommandExt;`). Every `Command + Clone + 'static` type implements it.
`RelayCommand`, `CompositeCommand`, `DecoratorCommand` and
`ConfirmationDecoratorCommand` also have `can_execute` and `execute` inherently,
so their calls need no import.

`RelayCommandOf::with_parameter` is an inherent method. It returns a
`RelayCommand`, so the result takes every `CommandExt` helper.

A command that is not `Clone`, or an `Arc<dyn Command>`, uses the helpers
through an `Arc`. Pass `NO_PREDICATE` or `NO_HOOK` for an absent `wrap_with`
argument:

```rust
use vmx::{AsyncValue, CommandExt, NO_HOOK, NO_PREDICATE};

let command = save
    .confirm(|| AsyncValue::ready(true))
    .wrap_with(NO_PREDICATE, Some(begin_busy), Some(end_busy))
    .succeed_with(refresh);
```

Each helper moves its receiver into the wrapper it returns. VMx command clones
share state, so keep a clone to keep using the receiver directly.

`AsyncRelayCommand` implements `Command`. Use it as `Arc<dyn Command>` or as
the inner command of `DecoratorCommand` and `ConfirmationDecoratorCommand`.

The error channel is `error_stream()`, a hot `CommandErrorStream`. It delivers
each fire-and-forget failure once as the original `VmxError` and completes on
disposal. The older `errors()` hubs carry only an `"error"` marker and are
deprecated (ADR-0137).

A panic caught by `ConfirmationDecoratorCommand` arrives as `VmxError::Other`
with the panic message, because a panic payload is not a clonable error.
`execute_async().join()` still returns the payload itself. A panic in the
`map` or `and_then` callback of a confirmation `AsyncValue` ends
`execute_async().join()` with that panic instead of blocking. Fire-and-forget
`execute` publishes it on `error_stream()` (ADR-0138).

`AsyncRelayCommand` runs an admitted execution on one worker thread. A rejected
`execute()` returns without starting a thread. Rejection causes are no action,
an execution already running, a false predicate, or a disposed command.
`execute_async()` always returns a `JoinHandle`, so a rejected awaited call
still costs one short-lived thread whose handle completes with `Ok(())`
(ADR-0140).

## 6.3.5. Triggers Or Imperative Raise?

Use a trigger when the predicate dependency already has an observable stream.
The command owns that subscription and every trigger emission publishes one
`CanExecuteChanged` notification.

Use the imperative method when host state changes through a non-observable API,
or when a binding adapter explicitly knows that a predicate may have changed.
The method publishes one notification only: it does not call the predicate,
execute the task, or start an async command.

=== "C#"

    ```csharp
    isDirty = true;
    saveCommand.RaiseCanExecuteChanged();
    ```

=== "Python"

    ```python
    is_dirty = True
    save_command.raise_can_execute_changed()
    ```

=== "TypeScript"

    ```ts
    isDirty = true;
    saveCommand.raiseCanExecuteChanged();
    ```

=== "Swift"

    ```swift
    isDirty = true
    saveCommand.raiseCanExecuteChanged()
    ```

=== "Rust"

    ```rust
    is_dirty.store(true, Ordering::SeqCst);
    save_command.raise_can_execute_changed();
    ```

Repeated calls and trigger emissions remain additive. The same operation is
available on parameterized and async relay commands, including while an async
execution is in flight. Calls after disposal are safe no-ops.

The operation belongs to concrete relay commands. `CompositeCommand` and the
decorators forward inner `CanExecuteChanged` notifications but do not expose a
synthetic raise method. Retain the owning relay reference when decorating a
command that needs imperative invalidation.

To gate a command you did not build on an input outside the reactive graph, such as a
host flag with a change stream, do not wrap it with `wrapWith`: the decorator raises only
when its inner command raises. Build a relay command whose predicate reads the input and
the inner command, whose task runs the inner command, and whose triggers merge the inner
command's change stream with the input's stream (ADR-0356). Disposing the relay releases
both subscriptions and leaves the inner command to its owner. A Boolean `DerivedProperty`
works the same way through its change stream.

<!-- checked-snippet: langs/typescript/tests/unit/decoratorGateRecipe.test.ts#decorator-gate -->

```typescript
const gated = RelayCommand.builder()
  .predicate(() => host.isOnline && save.canExecute())
  .task(() => save.execute())
  .triggers(merge(save.canExecuteChanged, onlineChanged))
  .build();
```

The trigger call differs by flavor. C# passes an `IObservable<Unit>` to `Triggers`, and it
turns the inner event into a stream with `Observable.FromEventPattern`. Python passes
`rx.merge(save.can_execute_changed, online_changed)` to `triggers`. Swift passes
`save.canExecuteChanged.merge(with: onlineChanged).eraseToAnyPublisher()` to `triggers`.
Rust calls `trigger` twice, once with `save.can_execute_changed()` and once with the host
hub's stream.

### 6.3.5.1. Blocked Reason

A relay or async command can say why it is blocked. The builder's
`blockedReason` step takes a function that returns the application's text, or
`null`. A non-null reason makes `canExecute()` false, so the reason never
disagrees with the gate. `blockedReason()` returns the text for a view to show
beside a disabled control.

Core never formats or localizes the text. A disposed command reports no reason,
and an async command reports none while it runs. A view re-reads the reason on
`canExecuteChanged`. Raise that notification, through a trigger or
`raiseCanExecuteChanged()`, when an input of the reason changes. A parameterized
command passes its parameter to the function.

<!-- checked-snippet: langs/typescript/tests/unit/blockedReasonRecipe.test.ts#blocked-reason -->

```ts
let credits = 40;
const creditsChanged = new Subject<void>();
const buy = RelayCommand.builder()
  .task(() => {
    credits -= 100;
  })
  .blockedReason(() => (credits < 100 ? "Not enough credits" : null))
  .triggers(creditsChanged)
  .build();

// The view re-reads the gate and the reason on each notification.
const buyButton = { enabled: false, tooltip: "" };
buy.canExecuteChanged.subscribe(() => {
  buyButton.enabled = buy.canExecute();
  buyButton.tooltip = buy.blockedReason() ?? "";
});

creditsChanged.next(); // still short: disabled, with the reason as tooltip
credits = 120;
creditsChanged.next(); // enough credits: enabled, no tooltip
```

## 6.3.6. Example

Canonical relay-command shape, closing the current tab of a composite:

=== "TypeScript"

    ```ts
    // currentChanged: an Observable that emits when tabs.current changes.
    const closeTab = RelayCommand.builder()
      .predicate(() => tabs.current !== null)
      .task(() => {
        const current = tabs.current;
        if (current !== null) tabs.remove(current);
      })
      .triggers(currentChanged)
      .build();
    ```

The same normative command structure appears in all five flavors, with casing
and trait-import changes. The Notes Workspace editor and delete flows are
concrete examples.

To bind a form's approval, bind `form.approveCommand` directly. Its
`CanExecute` turns false while a save is in flight (ADR-0143).

To wrap a parameterized command, fix its parameter first. `withParameter`
returns a parameterless relay command that reads the parameter each time it
runs, so this confirmation removes the tag that is selected when the user
confirms:

```ts
const removeSelected = confirm(
  withParameter(removeTag, () => selectedTag),
  () => dialogService.confirm("Remove the tag?"),
);
```

Disposing `removeSelected` does not dispose `removeTag`. The C# and Python
wrappers also pass the parameter they receive to each inner command
(ADR-0009).

### 6.3.6.1. Passing Results Between Async Steps

Commands return no value. To use one step's result in the next, await the steps inside one async task (ADR-0353).

<!-- checked-snippet: langs/typescript/tests/unit/asyncResultsRecipe.test.ts#results-in-a-command -->

```typescript
function saveAndSummarize(api: NotesApi, draft: () => Draft, show: (summary: string) => void) {
  return AsyncRelayCommand.builder()
    .task(async (signal) => {
      const saved = await api.save(draft(), signal);
      const note = await api.read(saved.id, signal);
      show(toSummary(note));
    })
    .build();
}
```

A loader composes the same way:

<!-- checked-snippet: langs/typescript/tests/unit/asyncResultsRecipe.test.ts#results-in-a-loader -->

```typescript
function summaryResource(api: NotesApi, id: string, hub: IMessageHub, dispatcher: IDispatcher) {
  return new AsyncResourceVM<string>({
    name: "summary",
    hub,
    dispatcher,
    loader: async (signal) => toSummary(await api.read(id, signal)),
  });
}
```

- A failure rejects the awaited `executeAsync` once. A fire-and-forget `execute` reports it once on `errors`.
- A loader failure becomes `Error` state once (spec 23 §7).
- C#, Python and Swift use `await` the same way.
- Rust composes `AsyncValue` with `map` and `and_then`.

### 6.3.6.2. Overlapping Runs

An `AsyncRelayCommand` admits one run at a time. A start while a run is in flight is a
no-op and sends no notification (spec 04 §10.2). Commands have no other admission policy
(ADR-0360). Choose by what the run is for.

**An external effect** (save, approve, send): keep the command as it is. A dropped start
cannot repeat an effect, and a cancellation cannot undo an effect that the running call
already committed.

**A result to show** (search results, a preview): use an `AsyncResourceVM` (docs §6.5.3).
Each admitted start cancels the previous loader, and only the newest result is published
(spec 23 §6). To restart on demand, call `refresh()` (spec 23 §4):

<!-- checked-snippet: langs/typescript/tests/unit/commandAdmissionRecipes.test.ts#restart-latest -->

```typescript
const results = new AsyncResourceVM<string>({
  name: "results",
  hub,
  dispatcher,
  // The loader reads its input when it starts.
  loader: (signal) => api.search(query, signal),
});
// Each run cancels the previous one; only the newest result is published.
const searchNow = RelayCommand.builder()
  .task(() => {
    void results.refresh();
  })
  .build();
```

The loader reads its input when it starts, so each restart uses the newest input. Nothing
waits in a queue, so no input is held between runs.

**One more run after the current one** (save the newest draft once the current save ends):
keep one command and a flag. The completion notification starts one more run when a request
came in during a run:

<!-- checked-snippet: langs/typescript/tests/unit/commandAdmissionRecipes.test.ts#coalesce-latest -->

```typescript
let again = false;
const save = AsyncRelayCommand.builder()
  .task(async (signal) => {
    again = false; // clear before reading, so a later request runs again
    await api.persist(draft, signal);
  })
  .build();
// The completion notification starts one more run if a request came in.
const rerun = save.canExecuteChanged.subscribe(() => {
  if (again) save.execute();
});
const requestSave = (): void => {
  again = true;
  save.execute(); // a no-op while a run is in flight
};
const cancelSave = (): void => {
  again = false;
  save.cancel();
};
```

The run clears the flag before it reads the draft, so a request at any time during a run
causes exactly one more run, which reads the newest draft. `cancelSave` drops a waiting
request. The owner unsubscribes `rerun` when it disposes `save`. In C#, Swift and Rust the
completion notification runs on the thread where the task ends, so keep the flag in an atomic
or lock-protected Boolean.

VMx has no first-in-first-out queue and no bounded parallel runs. For independent items, give
each item its own command, for example in a per-item view-model.

### 6.3.6.3. Confirming Async Work

`ConfirmationDecoratorCommand` asks once per call. It keeps no in-flight state and takes no
cancellation, so two quick calls can open two prompts (spec 04 §8.3.2). When a confirmed action
must run once at a time or be cancellable, ask inside the task of an `AsyncRelayCommand`
instead (ADR-0361):

<!-- checked-snippet: langs/typescript/tests/unit/confirmInAsyncCommandRecipe.test.ts#confirm-in-task -->

```typescript
const deleteNote = AsyncRelayCommand.builder()
  .predicate(() => note.canDelete)
  .task(async (signal) => {
    const confirmed = await dialogs.confirm("Delete this note?");
    // Cancelled, disposed, or no longer allowed while the prompt was open.
    if (!confirmed || signal.aborted || !note.canDelete) return;
    await api.deleteNote(signal);
  })
  .build();
```

The command is in flight from the start of the prompt, so a second call opens no second prompt
(spec 04 §10.2). After the prompt, the task checks the answer, its signal (`cancel()` and
disposal abort it), and the host predicate. It reads `note.canDelete`, not
`deleteNote.canExecute()`, which is false while the command runs. A fault rejects the awaited
`executeAsync()` once; a fire-and-forget `execute()` reports it on `errors`. Code cannot close a
plain `confirm` prompt: after a cancel the prompt stays open, the command stays in flight until
the user answers, and then it starts nothing.

In the other flavors, check the task's cancellation at the same point: C#
`token.IsCancellationRequested`, Swift `Task.isCancelled`, Rust `token.is_cancelled()`. In
Python, `cancel()` raises `CancelledError` inside the awaited prompt, so the code after it does
not run.

When the host presents VM-backed modals (`IModalDialogService`, spec 19 §3), close the prompt on
cancel by disposing the modal from the signal:

<!-- checked-snippet: langs/typescript/tests/unit/confirmInAsyncCommandRecipe.test.ts#confirm-closable -->

```typescript
const deleteNote = AsyncRelayCommand.builder()
  .task(async (signal) => {
    const modal = new ModalVM<boolean>(false);
    // A cancel or dispose closes the prompt with its cancellation result.
    signal.addEventListener("abort", () => modal.dispose(), { once: true });
    if (!(await host.present(modal)) || signal.aborted) return;
    await api.deleteNote(signal);
  })
  .build();
```

Disposing the modal resolves it with its cancellation result, `false`, so the task returns. The
command never disposes the dialog service. Keep `ConfirmationDecoratorCommand` for a command you
did not build when one prompt per call is acceptable.

### 6.3.6.4. Async Actions With An Argument

`AsyncRelayCommand` has no typed-parameter variant. Its task receives only the cancellation
channel. C# and Python accept a parameter on `Execute`, `ExecuteAsync` and `BlockedReason`, and
ignore it (spec 04 §10.1). An async action that needs an argument reads it from view-model state,
or each item view-model owns its own command. Each item then has its own in-flight gate, so a save
on one row does not block the others (ADR-0416). Each `NoteVM` in the notes showcase owns its
save command:

```ts
this.#saveCommand = this.own(
  AsyncRelayCommand.builder()
    .predicate(() => this.canSave(this))
    .task(async () => { await this.#performSave(this); })
    .build(),
);
```

### 6.3.6.5. Running Async Steps In Order

`CompositeCommand`, `PrecedeWith` and `SucceedWith` start their commands in order and do not
wait for async work (spec 04 §8.1). To finish one async step before the next starts, await each
step in one async command (ADR-0427):

<!-- checked-snippet: langs/typescript/tests/unit/asyncStepsRecipe.test.ts#required-steps -->

```ts
function inOrder(save: IAsyncCommand, refresh: IAsyncCommand): AsyncRelayCommand {
  return AsyncRelayCommand.builder()
    // The sequence can start when its first step can.
    .predicate(() => save.canExecute())
    .task(async (signal) => {
      // Each await waits until the step finishes. A failure rejects here,
      // so the later step never starts.
      await save.executeAsync(signal);
      if (signal.aborted || !refresh.canExecute()) return;
      await refresh.executeAsync(signal);
    })
    .triggers(save.canExecuteChanged)
    .triggers(refresh.canExecuteChanged)
    .build();
}
```

- A failure rejects the awaited `executeAsync` and stops the sequence.
- Cancel the sequence, not a step. A step's own `cancel()` resolves quietly, so the sequence goes
  on. Build the step with `throwOnCancel()` if its cancellation must stop the sequence.
- Bind the sequence's `isExecuting` for busy state.
- The same shape works in C# (`await save.ExecuteAsync(null, token)`), Python
  (`await save.execute_async()`) and Swift (`try await save.executeAsync()`). In Rust, start
  each step with `as_async()` and `wait()` on its `AsyncValue` before starting the next.

### 6.3.6.6. Awaited And Confirmed Save And Delete Per Item

`ModeledCrudCommands` runs synchronous actions over a composite's current child (spec 06 §7).
When each item saves and deletes itself, and the caller must await the result, give each item its
own commands (ADR-0431):

<!-- checked-snippet: langs/typescript/tests/unit/awaitedCrudRecipe.test.ts#awaited-confirmed-crud -->

```typescript
const saveCommand = AsyncRelayCommand.builder()
  .task(async () => {
    await repository.save(note);
  })
  .build();
const deleteCommand = AsyncRelayCommand.builder()
  .task(async (signal) => {
    // Read the dialog service when the user deletes, not when the note is built.
    const confirmed = await services.dialog.confirm(`Delete "${note.title}"?`);
    if (!confirmed || signal.aborted) return;
    await repository.delete(note.id);
  })
  .build();
```

Read the dialog service inside the task, so a service replaced after the item is built is the one
asked. Asking inside the task also opens only one prompt when the user clicks twice
([§6.3.6.3](#6363-confirming-async-work) has the cancellation rules and the other flavors).

### 6.3.6.7. Labelled Actions

A VMx command has no label and no id. For an action bar or a menu, keep a record of your own
that pairs display text with a command. VMx ships no such record
([ADR-0456](../../../spec/ADRs/0456-no-labelled-command-record.md)).

=== "C#"

    ```csharp
    using System.Windows.Input;

    public sealed record ActionVM(string Label, ICommand Command);
    ```

=== "Python"

    ```python
    from dataclasses import dataclass

    from vmx import Command


    @dataclass(frozen=True, slots=True)
    class ActionVM:
        label: str
        command: Command
    ```

=== "TypeScript"

    ```ts
    import type { ICommand } from "@thekaveh/vmx";

    export interface ActionVM {
      readonly label: string;
      readonly command: ICommand;
    }
    ```

=== "Swift"

    ```swift
    import VMx

    struct ActionVM: Equatable {
        let label: String
        let command: any Command

        // `Command` is not `Equatable`, so compare the command instance.
        static func == (lhs: ActionVM, rhs: ActionVM) -> Bool {
            lhs.label == rhs.label && lhs.command === rhs.command
        }
    }
    ```

=== "Rust"

    ```rust
    pub struct Action {
        pub label: String,
        pub command: std::sync::Arc<dyn vmx::Command>,
    }
    ```

- The view reads `CanExecute` on the command, and reads it again on each `CanExecuteChanged`.
  The [blocked reason](#6351-blocked-reason) also stays on the command.
- The label is application text. A localized application resolves it with its own `ILocalizer`
  (spec 17 §2).
- The record owns nothing. The view-model that builds a command disposes it.
- Give the record more fields when your view needs them, such as an id or a group. Key gestures
  and their hints stay in the host
  ([ADR-0423](../../../spec/ADRs/0423-no-key-binding-table-package.md)).

The Notes Workspace apps build their action bars from such a record:

- C#: [ActionVM.cs](../../../examples/csharp/avalonia/NotesShowcase/ViewModels/ActionVM.cs)
- Python: [action_vm.py](../../../examples/python/textual/notes_showcase/src/notes_showcase/viewmodels/action_vm.py)
- TypeScript: [actionVM.ts](../../../examples/typescript/react/notes-showcase/src/viewmodels/actionVM.ts)
- Swift: [ActionVM.swift](../../../examples/swift/notes-showcase/Sources/NotesShowcaseCore/ViewModels/ActionVM.swift)

## 6.3.7. Common Pitfalls

- Depending on mutable state in `CanExecute` without a trigger that raises
  `CanExecuteChanged` or an explicit imperative raise at the mutation site.
- Polling every command on every UI render instead of subscribing to
  `CanExecuteChanged` and invalidating only when the predicate may have changed.
- Swallowing async confirmation or approve failures instead of observing their
  error channels.
- Re-implementing pre/post/confirm composition manually instead of using the
  decorator and fluent surfaces.
- Forgetting to dispose a wrapper that a control still observes: it stays alive while
  the control holds its handler.
- Clearing a busy flag in a `DecoratorCommand` post-action around an async command.
  The post-action runs when the work starts. Bind the async command's
  `IsExecuting`, or release resources in a `try`/`finally` inside the async task.
- Passing an argument to `AsyncRelayCommand.ExecuteAsync` in C# or Python and
  expecting the task to receive it.

## 6.3.8. Related Primitives

- [Composite Family](viewmodel-families/composite-family.md)
- [FormVM](viewmodel-families/specialized/form-vm.md)
- [Services, Messages & Dispatching](services-messages-dispatching.md)
