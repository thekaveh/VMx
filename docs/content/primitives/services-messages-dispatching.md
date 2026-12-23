# 6.6. Services, Messages & Dispatching

## 6.6.1. When To Use It

Use this layer when the question is coordination rather than structure:
cross-VM messages, scheduler choice, host dialogs, notification routing, or
null-object defaults for headless code and tests.

## 6.6.2. Shape And Ownership

The core services are:

- `IMessageHub` / `MessageHub`
- the additive transaction capability (`ITransactionalMessageHub` /
  `TransactionalMessageHubProto` / `TransactionalMessageHubProtocol`)
- `IDispatcher` / `RxDispatcher`
- `IDialogService`
- `INotificationHub` in the opt-in notifications package
- null variants for the service contracts

The core message families are:

- `PropertyChangedMessage`
- `ConstructionStatusChangedMessage`
- `TreeStructureChangedMessage`
- `FormRevertedMessage`
- `CollectionChangedMessage`, which the hub-aware collections,
  `ObservableDictionary`, and the `CompositeVM` and `GroupVM` containers send
  (containers: one message per local change, and one `Reset` per batch that
  changes the collection, ADR-0142)

### 6.6.2.1. Passing Services At A Composition Root

Builders of root VMs require a hub and a dispatcher. VMx has no default
dispatcher on them (ADR-0412), because the scheduler is the host's choice.

Create the hub and the dispatcher once, at the composition root. Then apply
them to each root builder with a helper:

<!-- checked-snippet: langs/typescript/tests/unit/compositionRootServicesRecipe.test.ts#composition-root-services -->

```ts
interface AcceptsServices<B> {
  services(hub: IMessageHub, dispatcher: IDispatcher): B;
}

// Created once at the composition root.
function createAppServices(dispatcher: IDispatcher = RxDispatcher.immediate()) {
  const hub = new MessageHub();
  return {
    hub,
    dispatcher,
    apply<B extends AcceptsServices<B>>(builder: B): B {
      return builder.services(hub, dispatcher);
    },
  };
}
```

The other flavors use the same pattern:

- C#: call `builder.Services(hub, dispatcher)` inside a static helper, or call
  `Services(IServiceProvider)` with dependency injection.
- Python:
  `def with_app_services(builder): return builder.services(hub, dispatcher)`.
- Swift and Rust: a helper that calls `services(hub, dispatcher)`.

Members registered with `member()` take the owner's dispatcher (ADR-0236;
#669 implements it). The helper is only for VMs that the host builds itself.

## 6.6.3. Lifecycle And Messaging

Important runtime rules from the spec:

- the message hub is hot and non-replaying
- single-producer send order is FIFO
- subscriber exceptions do not break the hub
- transactions defer every typed message until the outermost scope exits;
  messages are preserved and drained FIFO rather than merged
- subscriber-generated messages append to the current iterative drain instead
  of recursively re-entering the Rx subject
- property-changed and collection-changed emissions go to the foreground. An
  implementation either sends them on the foreground dispatcher, or lets
  subscribers observe them on the foreground (spec/11 §3)
- background lifecycle work publishes intermediate state immediately. It sends
  the terminal completion on the foreground
- in Rust, a container with background children stays transient until those
  children settle. Thus `construct()` can return `Ok` while the container is
  still transient. Rust containers report background child failures on
  `background_errors()`

Thread-safe hubs atomically claim teardown, so racing callers still complete
and clear owned state once. See the [Disposal Contract](disposal-contract.md).

No hub retains the messages it delivers. A test or diagnostic that needs to
inspect traffic opts in: Rust attaches a bounded `MessageRecorder` with
`hub.record(capacity)`, and TypeScript wraps a hub in `RecordingMessageHub` from
`@thekaveh/vmx/testing`. A recorder sees each accepted message in delivery order
and never changes delivery (ADR-0141).

Rust dialog, modal, notification-waiter, and confirmation-gate awaitables use
`AsyncValue<T>`. The handle implements `Future` for async hosts and `wait()` for
synchronous hosts, keeping the core independent of Tokio or another executor.

### 6.6.3.1. Application Request Messages

A request from a view-model to its host, such as a navigation request, is an
application message type. The hub carries any `IMessage`, so VMx adds no
request family:

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#request-message -->

```typescript
// An application message: the hub carries any IMessage.
class NavigateRequest implements IMessage {
  constructor(
    readonly sender: unknown,
    readonly senderName: string,
    readonly route: string,
  ) {}
}
```

The host subscribes to that type and acts on each request:

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#request-host -->

```typescript
// Subscribe the host before any view-model can send a request.
const host = hub.messages
  .pipe(filter((m): m is NavigateRequest => m instanceof NavigateRequest))
  .subscribe((request) => router.navigate(request.route));

hub.send(new NavigateRequest(toolbar, toolbar.name, "/settings"));
```

In Python, a frozen dataclass with `sender_object` and `sender_name` is an application message:

<!-- checked-snippet: langs/python/tests/unit/messages/test_messages_of.py#request-message -->

```python
@dataclass(frozen=True)
class NavigateRequest:
    """An application message: the hub carries any Message."""

    sender_object: object
    sender_name: str
    route: str
```

The Python host subscribes with `messages_of`, which keeps only that class and types the handler's argument:

<!-- checked-snippet: langs/python/tests/unit/messages/test_messages_of.py#request-host -->

```python
# Subscribe the host before any view-model can send a request.
def on_navigate(request: NavigateRequest) -> None:
    routes.append(request.route)  # typed: no isinstance test, no cast

host = messages_of(hub, NavigateRequest).subscribe(on_navigate)

hub.send(NavigateRequest(toolbar, toolbar.name, "/settings"))
```

Requests follow the hub delivery rules. Rust adds one limit:

- **No replay.** The hub is hot. A request sent before the host subscribes is
  lost. Subscribe the host before any view-model can send a request.
- **Every subscriber receives it.** The hub picks no handler and returns no
  reply. If two hosts subscribe, both act on the request.
- **Rust.** `Message::Custom` has only the sender fields and a `name`, so a
  Rust request carries no payload (#673).

### 6.6.3.2. Delayed Work

The dispatcher takes work without a delay. Delayed work runs on an injected
scheduler instead (spec/11 §6, ADR-0219). The scheduler has a current time
and runs an action once after a delay. `DelayedTask` holds at most one pending
action on it. The action runs where the scheduler runs it, never through
`IDispatcher`. A host that needs UI-thread delivery passes a UI scheduler.
See [Delayed Work By Flavor](state-reactive-helpers.md#6532-delayed-work-by-flavor)
for the schedulers and recipes.

### 6.6.3.3. Returning To The Foreground After Awaited Work

VMx does not move a continuation back to the foreground (spec/11 §3.1,
ADR-0195). After awaited work, schedule the state change on the dispatcher's
foreground target. The view-model may be disposed before the work runs, so
check its status first. The immediate and null dispatchers run the work
inline. VMx adds no helper for this hop (ADR-0420).

=== "C#"

    ```csharp
    var notes = await _store.LoadAsync(id, ct).ConfigureAwait(false);
    Dispatcher.Foreground.Schedule(() =>
    {
        if (Status == ConstructionStatus.Disposed) return; // the hop can run after dispose
        Notes = notes;
    });
    ```

=== "Python"

    ```python
    notes = await self._store.load(note_id)

    def apply(_scheduler: object, _state: object) -> None:
        if self.status is ConstructionStatus.DISPOSED:
            return
        self.notes = notes

    self._dispatcher.foreground.schedule(apply)
    ```

=== "TypeScript"

    ```typescript
    const notes = await this.#store.load(noteId);
    this._dispatcher.foreground.schedule(() => {
      if (this.status === ConstructionStatus.Disposed) return;
      this.notes = notes;
    });
    ```

=== "Swift"

    Swift view-models that await work can copy this bridge from the flagship;
    it resumes after the foreground work ran.

    <!-- checked-snippet: examples/swift/notes-showcase/Sources/NotesShowcaseCore/ViewModels/ForegroundExecution.swift#swift-foreground-hop -->

    ```swift
    /// Bridges VM state work onto the injected foreground dispatcher and resumes
    /// only after the work has completed. The example keeps UI executor policy in
    /// the host dispatcher instead of imposing `MainActor` on VMx protocols.
    func performOnForeground<Value: Sendable>(
        using dispatcher: Dispatcher,
        _ work: @escaping () -> Value
    ) async -> Value {
        await withCheckedContinuation { continuation in
            dispatcher.scheduleForeground {
                continuation.resume(returning: work())
            }
        }
    }
    ```

    Inside the work, check `status == .disposed` before you change state.

=== "Rust"

    ```rust
    let notes = store.load(note_id)?; // on a worker thread
    let target = vm.clone();
    dispatcher.dispatch(Box::new(move || {
        if target.status() == ConstructionStatus::Disposed {
            return;
        }
        target.set_notes(notes);
    }));
    ```

## 6.6.4. Cross-Language Surface

| Service            | Purpose                                              |
| ------------------ | ---------------------------------------------------- |
| `IMessageHub`      | hot pub/sub for framework messages                   |
| `IDispatcher`      | foreground/background scheduler pair                 |
| `IDialogService`   | request/response host dialogs and modal presentation |
| `INotificationHub` | fire-and-forget notification stream                  |

## 6.6.5. TypeScript Raw-Message Narrowing

TypeScript exports four predicates for classifying mixed raw `IMessage`
streams and arrays. Their unary overloads can be passed directly to RxJS or
array filters; an inline constraint object adds exact sender/source and
family-specific matching. Sender and source matching uses object identity.

```typescript
import {
  ConstructionStatus,
  isCollectionChanged,
  isConstructionStatusChanged,
  isPropertyChanged,
  isTreeStructureChanged,
  ServicedObservableCollection,
} from "@thekaveh/vmx";
import { filter } from "rxjs";

interface Note {
  readonly title: string;
}

const notes = new ServicedObservableCollection<Note>(hub);

const propertyChanges = hub.messages.pipe(filter(isPropertyChanged));

const modelChanges = hub.messages.pipe(
  filter((message) =>
    isPropertyChanged(message, { sender: vm, propertyName: "model" }),
  ),
);

const addedNotes = hub.messages.pipe(
  filter((message) =>
    isCollectionChanged(message, {
      source: notes,
      action: "add",
    }),
  ),
);

const constructed = hub.messages.pipe(
  filter((message) =>
    isConstructionStatusChanged(message, {
      sender: vm,
      status: ConstructionStatus.Constructed,
    }),
  ),
);

const reparented = hub.messages.pipe(
  filter((message) =>
    isTreeStructureChanged(message, { sender: root, change: "reparented" }),
  ),
);
```

The sender generic is inferred only when a sender constraint is supplied and
checked. Collection predicates always retain `CollectionChangedMessage<unknown>`,
even when the source is a typed `ServicedObservableCollection<TItem>`: source
identity cannot prove a payload type because public message factories accept
sender and item types independently. An explicitly present `undefined`
constraint is compared exactly, while an omitted field is ignored.
Each predicate also matches a message from a second copy of the package, because
it classifies by shape as well as by class (ADR-0163, ADR-0342).

Use `whenPropertyChanged(hub, sender, propertyName)` when those three inputs are
already known and the subscriber needs the matching message. Pass an array,
such as `["plot", "range"]`, to watch several properties of one sender with one
hub subscription. C# takes further name arguments or a `string[]`; Python and
Swift take further name arguments (spec/03 §7.2, ADR-0160). Use
`propertyValueChangedMessagesFor(hub, sender, propertyName)` when it needs the
current property value instead. The raw predicates are the appropriate choice
when classifying a mixed message stream or array, especially when one pipeline
must recognize several message families.

### 6.6.5.1. Watching Several Properties Of One Source

To watch several properties of one source, pass all the names to
`whenPropertyChanged`. It makes one hub subscription and emits each matching
message once, in hub order (spec/03 §7.2, ADR-0160). The header below publishes a `label` change when the editor's `title` or
`dirty` property changes:

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#watch-properties -->

```typescript
class HeaderVM extends ComponentVMBase {
  readonly #editor: EditorVM;

  constructor(editor: EditorVM, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "header", hub, dispatcher });
    this.#editor = editor;
    // One owned hub subscription for both watched properties.
    this.own(
      whenPropertyChanged(editor.hub, editor, ["title", "dirty"]).subscribe(() =>
        this._notifyPropertyChanged("label"),
      ),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get label(): string {
    return this.#editor.dirty ? `${this.#editor.title} *` : this.#editor.title;
  }
}
```

In a raw-message pipeline, combine `isPropertyChanged` with a set of names
(ADR-0094). Pass the subscription to `own()`, or unsubscribe it when you
dispose its owner:

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#watch-properties-predicate -->

```typescript
const watched = new Set(["title", "dirty"]);
const subscription = editor.hub.messages
  .pipe(filter((m) => isPropertyChanged(m, { sender: editor }) && watched.has(m.propertyName)))
  .subscribe(() => refreshHeader());
```

## 6.6.6. Imperative Selected-State Bridge

Use `subscribeValue` when a renderer, audio engine, canvas host, shader bridge,
or other imperative consumer needs selected state from one fixed VM. It
evaluates a selector after every property message from that VM and invokes the
callback only when the selected value changes. This is a change-driven bridge,
not a frame-polling loop.

The idiomatic entry points and teardown handles are:

| Flavor     | Entry point                                                                                                     | Returned handle   | Teardown          |
| ---------- | --------------------------------------------------------------------------------------------------------------- | ----------------- | ----------------- |
| C#         | `source.SubscribeValue(selector, callback, equalityComparer?, fireImmediately?)`                                | `IDisposable`     | `Dispose()`       |
| Python     | `subscribe_value(source, selector, callback, *, equality=None, fire_immediately=False)`                         | `DisposableBase`  | `dispose()`       |
| TypeScript | `subscribeValue(source, selector, callback, { equality?, fireImmediately? })`                                   | `Subscription`    | `unsubscribe()`   |
| Swift      | `subscribeValue(source, selector:, callback:, isEqual:, fireImmediately:)` or the `Equatable` overload          | `AnyCancellable`  | `cancel()`        |
| Rust       | `hub.subscribe_value(sender_id, selector, callback, options)`                                                   | `Subscription`    | `dispose()`       |

Setup is synchronous. The selector runs once to establish the initial value.
With immediate delivery enabled, the callback receives `(initial, initial)`
before the hub subscription is attached. A later change invokes it as
`(current, previous)`. The baseline is updated before the callback, so a
re-entrant source mutation compares against the newest value.

Every matching property message reevaluates the selector once, even when a
different source property triggered the message. Equality then decides whether
to call the callback. Defaults are `EqualityComparer<TValue>.Default`, `==`,
`Object.is`, Swift `Equatable.==`, and Rust `PartialEq`; every flavor also
accepts custom equality. Messages from other senders and non-property message
families never evaluate the selector.

Hub batches stay lossless: the helper examines every matching message. Because
the selector reads current state at delivery time, several queued messages may
all observe the same final snapshot, and equality may reduce those observations
to one callback. That is final-snapshot suppression, not message coalescing.

Initial selector and immediate-callback failures propagate synchronously, and
no subscription is attached. Delivery-time selector, equality, and callback
failures follow the flavor's HUB-007 subscriber-failure path; they cannot break
the hub or another subscriber. A failed callback does not roll back the already
updated baseline.

The callback and everything it captures belong to the host. VMx does not
automatically register the returned handle with the observed VM. Dispose or
cancel it with the host adapter; after teardown, no later message invokes the
selector, equality, or callback.

The source set is deliberately fixed. `subscribeValue` does not discover
collection members, track selector dependencies, or resubscribe when membership
changes. Use `AggregateChangeStream` (ADR-0098) for dynamic member fan-in.

### 6.6.6.1. Observing Same-Value Republishes

The default equality hides a same-reference republish. `republishModel()` sends
a `model` message for the retained model, and `Object.is` reports no change.
The selector still runs for each property message from the source (SUBV-002,
ADR-0095 §3). An equality that always returns `false` therefore calls the
callback for each property message from the source, including messages for
other properties:

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#republish -->

```typescript
const renders: Note[] = [];
const subscription = subscribeValue(
  note,
  (vm) => vm.model,
  (model) => renders.push(model),
  // Never equal: each property message from `note` calls the callback.
  { equality: () => false },
);

note.model.title = "Edited in place";
note.republishModel(); // same reference as before
```

### 6.6.6.2. Binding Nested Values

A child view-model sends its own property messages. Bind to the child directly.
The parent does not need to re-announce, or bubble, the child's changes:

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#nested-child -->

```typescript
// The child sends its own PropertyChangedMessage. Bind to it directly.
const subscription = subscribeValue(panel.chart, (chart) => chart.plot, draw);
```

A selector can also read across view-models on one hub. In React,
`useVmx(store, () => panel.chart.plot)` runs its selector again after each
message on the store's hub, so the child's message updates the view. See
[React Integration](../integration/react.md).

## 6.6.7. Hub Transactions

Use a hub transaction when one logical operation mutates several viewmodels and
observers must not see intermediate state (ADR-0082). The API is idiomatic
per flavor:

| Flavor     | Transaction scope                    |
| ---------- | ------------------------------------ |
| C#         | `hub.Batch(() => { ... })`           |
| Python     | `with hub.batch(): ...`              |
| TypeScript | `hub.batch(() => { ... })`           |
| Swift      | `try hub.batch { ... }`              |
| Rust       | <code>hub.batch(&#124;&#124; { ... })</code> |

In C#, `Batch` is on `ITransactionalMessageHub`, which `MessageHub` implements.
A variable typed as `IMessageHub` must be a `MessageHub` or an
`ITransactionalMessageHub` to call it.

The scope is lossless. If it sends `A`, `B`, and `C`, every current subscriber
receives `A`, `B`, and `C` exactly once after the outermost scope exits. Nested
scopes flatten. If the body raises, queued messages drain first and the original
error is then rethrown. Disposing the hub clears the undelivered queue.

An ordinary top-level send is synchronous. If a subscriber sends another
message, that message waits behind the in-flight message. All subscribers
therefore finish `A` before any starts `B`.

Threaded flavors serialize another producer behind the active transaction. They
then deliver on that producer's calling thread, also from inside a callback.
Unrelated busy targets therefore still wait synchronously.

The only exception is an actual cross-hub thread wait cycle (ADR-0119). C#,
Python, Swift, and Rust each record hub, lifecycle, and container membership
waits in one wait-for graph, so the cycle can also run through any of those
waits (ADR-0172). C#, Python, and Swift record their ownership waits there
too. Rust claims ownership without waiting, so it has no ownership wait.

In such a cycle, the send that would close the cycle enqueues and returns to
the active owner's drain. A disposal in that position records terminal intent
for the owner to finish. A cyclic batch borrows the target until its body
exits, so the owner cannot resume draining early.

A borrowed scope is itself a wait-for owner. Inside it, the borrower's own
send, batch, and disposal on that hub do not wait. A drainer with an empty
queue does not wait for the borrow: the borrow's exit drains what its body
sent. In one rare case, a drainer with queued messages would close a cycle by
waiting for the borrow. It then hands its queued messages to the borrow's
exit, so its outermost send returns before they are delivered. Specification
chapter 03 §4.2 states the rules.

Keep transaction bodies short. Never wait for a thread that is itself trying to
send through the same hub.

Development builds bound a drain cycle and report the involved message types.
TypeScript detects Node development/test mode automatically; browser adapters
enable the same guard explicitly with
`new MessageHub({ developmentDiagnostics: true })`. Browser defaults stay
unbounded so a production bundle never drops a large finite transaction. In
Python the bound is off by default. It turns on under `python -X dev`, or with
`MessageHub(development_diagnostics=True)`. `development_diagnostics=False`
turns it off even under `-X dev`. C#, Swift and Rust bound a drain in a Debug
build by default. `new MessageHub(developmentDiagnostics: false)`,
`MessageHub(developmentDiagnostics: false)` and
`MessageHub::with_development_diagnostics(false)` turn it off, and `true` turns
it on in any build.

### 6.6.7.1. Composing With Collection Batches

Collection-local batching and hub transactions solve different layers:

- a collection batch replaces several local mutation notifications with its
  defined reset/summary event;
- a hub transaction defers heterogeneous messages from the whole VM graph but
  never removes them.

Put the collection scope inside the hub scope. The collection emits its one
reset into the hub queue, sibling viewmodels enqueue their own typed messages,
and observers receive the complete FIFO only after both scopes close.

In the samples below, `notes` is a hub-connected `CompositeVM` of note
viewmodels, and `first` and `second` are note viewmodels.

=== "C#"

    ```csharp
    hub.Batch(() =>
    {
        using (notes.BatchUpdate())
        {
            notes.Add(first);
            notes.Add(second);
        }
        summary.Model = BuildSummary(notes);
    });
    ```

=== "Python"

    ```python
    with hub.batch():
        with notes.batch_update():
            notes.append(first)
            notes.append(second)
        summary.model = build_summary(notes)
    ```

=== "TypeScript"

    ```typescript
    hub.batch(() => {
      const update = notes.batchUpdate();
      try {
        notes.add(first);
        notes.add(second);
      } finally {
        update.dispose();
      }
      summary.model = buildSummary(notes);
    });
    ```

### 6.6.7.2. Coalescing Host Refresh

A hub transaction stays lossless, so a host adapter coalesces expensive work
itself. Wrap command-side multi-VM mutations in `hub.batch(...)`. Mark each
changed sender in a `ChangeSet`, and let a `DelayedTask` run one flush per
batch of marks (spec 21 §10):

<!-- checked-snippet: langs/typescript/tests/unit/coalescingHostRefreshRecipe.test.ts#coalescing-host-refresh -->

```typescript
const changes = new ChangeSet<unknown>();
const flush = new DelayedTask(asapScheduler); // one microtask per batch
changes.pending.subscribe(() => {
  flush.schedule(0, () => {
    app.refreshShell(changes.take());
    version += 1;
    for (const listener of listeners) listener();
  });
});
const sub = app.canvas.hub.messages.subscribe((message) => {
  changes.markChanged(message.sender);
});
```

`take()` empties the set before the refresh runs. A change made during the
refresh marks the set again, which emits `pending` and schedules the next
flush, so no change is lost.

For a transaction that publishes `N` messages to `S` subscribers, the hub
performs `N × S` message callbacks; it discards no typed event. All `N`
callbacks occur in one synchronous drain. A host adapter can therefore collapse
expensive rendering or derived-state refresh from `N` executions to one. It
keeps the full event stream.

## 6.6.8. Example

The Quickstart flow shows the minimal service pair every VM needs:

=== "Python"

    ```python
    hub: MessageHub[Message] = MessageHub()
    dispatcher = RxDispatcher.immediate()
    ```

From there, higher-level examples add `INotificationHub` and `IDialogService`
only where the workflow requires them.

## 6.6.9. Python asyncio Dispatcher Ownership

`RxDispatcher.asyncio(loop)` uses RxPY's
`AsyncIOThreadSafeScheduler(loop)` as its foreground scheduler, so background
lifecycle completion can safely wake and run on the supplied asyncio loop. The
host must capture that loop while it is running; VMx neither runs nor closes a
caller-provided loop. This scheduler gives terminal emissions host-loop
affinity, not general thread-safe VM mutation.

The `ThreadPoolScheduler` background executor is independent of asyncio's
default executor. The composition root must stop new submissions and await
admitted background hooks while the loop is still responsive before it
synchronously disposes VMs or subscriptions; disposal can wait for an active
foreign hook. It then shuts down the pool from outside that pool. An async host
can encode that order with its own admission tracker:

```python
import asyncio

from reactivex.scheduler import ThreadPoolScheduler


async def close_vmx(
    dispatcher, vms, subscriptions, stop_submissions, wait_for_background
) -> None:
    # Keep the loop responsive until all previously admitted hooks settle.
    stop_submissions()
    await wait_for_background()

    pool = dispatcher.background
    try:
        # It is now safe to synchronously release host-owned VMx resources.
        for subscription in subscriptions:
            subscription.dispose()
        for vm in vms:
            vm.dispose()
    finally:
        if isinstance(pool, ThreadPoolScheduler):
            await asyncio.to_thread(pool.executor.shutdown, wait=True)
```

Only close an event loop that the host created and owns. Desktop toolkits with
their own UI queue, such as Tkinter, need a host-owned foreground bridge for
background producers; an asyncio loop on another thread is not the Tk UI
thread.

### 6.6.9.1. Async Resource Operation Loops

A synchronous caller may launch Python `AsyncResourceVM` through
`load_command.execute()` without owning a running loop on that thread. VMx then
starts the operation on its shared daemon loop. Each resource
operation records the loop that created its loader task and cancellation
future. Direct `cancel()` or `dispose()` invalidates the resource generation and
state immediately; cancellation-future completion, loader-task cancellation,
and late callback registration execute on the recorded operation loop. The
linked async command can settle after that synchronous invalidation.

Operation-loop ownership does not dispatch state notifications, cleanup
callbacks, or arbitrary VM calls to a UI thread. Those retain the normal
dispatcher and calling-context contracts. An open stopped operation loop queues
native work until it restarts. If an application owns the loop, it must stop
new admissions, cancel resource work, and drain it while that loop can still
run before closing the loop. Once a loop is closed, VMx cannot finish pending
tasks, deliver callbacks discarded by closure, or force coroutine `finally`
blocks. The shared daemon loop used by the no-loop command fallback is VMx
infrastructure. VMx starts it, as the daemon thread `vmx-asyncio-runner`, on the
first fire-and-forget call made with no running loop, or on the first
`vmx.submit_background` call
([§6.6.9.3](#6693-running-your-own-coroutine-on-the-shared-loop)). It lives for
the rest of the process: neither VMx nor the application stops or closes it, and
work still pending on it when the interpreter exits is dropped.

The tracked
[`langs/python/tests/unit/state/test_async_resource_threading.py`](../../../langs/python/tests/unit/state/test_async_resource_threading.py)
executes the synchronous launch plus caller-thread cancellation and disposal:

```bash
cd langs/python
uv sync --locked --all-groups
PYTHONASYNCIODEBUG=1 uv run python -m pytest \
  tests/unit/state/test_async_resource_threading.py::test_no_loop_command_caller_cancels_on_operation_loop \
  -q
```

See [State & Reactive Helpers](state-reactive-helpers.md#653-async-resource-state)
for acquisition ownership and the [Disposal Contract](disposal-contract.md) for
terminal cleanup.

This recipe requires source 3.29.0 or later. PyPI 3.23.0 does not include this
operation-loop behavior. [Installation](../installation.md) shows how to install
the source line from a checkout.

```python
import asyncio
import threading

from vmx import (
    NULL_DISPATCHER,
    AsyncResourceStatus,
    AsyncResourceVM,
    Message,
    MessageHub,
)

started = threading.Event()
cancelled = threading.Event()


async def load_report() -> str:
    started.set()
    never_ready: asyncio.Future[str] = asyncio.get_running_loop().create_future()
    try:
        return await never_ready
    except asyncio.CancelledError:
        cancelled.set()
        raise


hub: MessageHub[Message] = MessageHub()
report = AsyncResourceVM(
    name="report",
    loader=load_report,
    hub=hub,
    dispatcher=NULL_DISPATCHER,
)

report.load_command.execute()
assert started.wait(3)
report.cancel()
assert report.state.status is AsyncResourceStatus.IDLE
assert cancelled.wait(3)

report.dispose()
hub.dispose()
```

### 6.6.9.2. Hosts That Forbid Worker Threads

Some hosts, such as Blender, do not support Python threads and run add-on code
with no running event loop. In such a host, `AsyncRelayCommand.execute()`,
`ConfirmationDecoratorCommand.execute()`, and `FormVM.approve_command.execute()`
would start the shared `vmx-asyncio-runner` thread. `submit_background()` always
starts it, so do not call it there. Call the awaitable forms
instead (`execute_async()`, `approve_async()`, and `AsyncResourceVM.load()` or
`reload()`) on an event loop that the host creates, steps from its own timer,
and closes:

<!-- checked-snippet: langs/python/tests/unit/services/test_host_loop_ownership.py#host-stepped-loop -->

```python
loop = asyncio.new_event_loop()  # created, stepped and closed by the host

def step_vmx_loop() -> None:
    """Run the callbacks that are ready, then return to the host."""
    loop.call_soon(loop.stop)
    loop.run_forever()

task = loop.create_task(save_command.execute_async())
# The host calls step_vmx_loop() from its own timer, on its own thread.
```

The awaited work runs on the host thread, and no thread starts. A failure
raises from the awaited task: read `task.exception()` once `task.done()` is
true. Before the host closes the loop, it cancels the tasks it created and
keeps stepping until `asyncio.all_tasks(loop)` is empty.
[`test_host_loop_ownership.py`](../../../langs/python/tests/unit/services/test_host_loop_ownership.py)
runs these steps.

### 6.6.9.3. Running Your Own Coroutine On The Shared Loop

Synchronous application code that starts a coroutine and keeps its result calls
`vmx.submit_background(coroutine)`. It schedules the coroutine on the VMx shared
daemon loop (the thread `vmx-asyncio-runner`) and returns a
`concurrent.futures.Future` at once. It uses that loop even when the calling
thread runs an event loop; code on a running loop that wants its own loop calls
`loop.create_task(coroutine)` instead. The result, a failure or a cancellation
arrives on the `Future`, and `Future.cancel()` cancels the task. Never call
`Future.result()` inside a coroutine that runs on the shared loop: the loop
would wait for itself.

<!-- checked-snippet: langs/python/tests/unit/services/test_background_loop.py#submit-background -->

```python
from vmx import submit_background

def start_load(symbol: str) -> Future[str]:
    """Start a load from synchronous code; the caller keeps the Future."""
    return submit_background(_load_series(symbol))

future = start_load("ACME")
assert future.result(timeout=5) == "ACME: loaded"
```

## 6.6.10. Common Pitfalls

- Treating the hub like a replaying event store. It is hot and current-subscriber
  only.
- Reading Rust's deprecated `MessageHub::history()`, which is always empty.
  Attach a `MessageRecorder` before the sends to inspect.
- Treating a hub transaction as message deduplication. It defers and orders;
  host adapters coalesce expensive rendering themselves, for example with a `ChangeSet` (§6.6.7.2).
- Waiting inside a transaction for another thread that must send through the
  same hub.
- Assuming background lifecycle completion arrives on a background thread in
  consumers. Terminal completion is foreground-marshalled by the reference
  implementations.
- Using dialogs for fire-and-forget notifications or using notification hubs for
  blocking user decisions.

## 6.6.11. Related Primitives

- [NotificationVM](viewmodel-families/specialized/notification-vm.md)
- [ModalVM](viewmodel-families/specialized/modal-vm.md)
- [Builders, Collections & Tree Utilities](builders-collections-tree-utilities.md)
