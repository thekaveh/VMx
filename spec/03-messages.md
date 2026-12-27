# 03 — Messages and the message hub

VMx uses a single hot pub/sub stream — the message hub — to convey property changes,
lifecycle status changes, and any future event types. In C#, Python, and
TypeScript, subscribers observe an Rx `IObservable<IMessage>`. Swift exposes a
Combine `AnyPublisher<any Message, Never>`, and Rust registers closures with
`MessageHub::subscribe` on its VMx-owned hot stream.

## 1. `IMessage` shape

Every message carries one sender identity and one diagnostic sender name. The
current public surfaces express that invariant as follows:

| Flavor     | Untyped message shape                                | Typed sender shape                             |
| ---------- | ---------------------------------------------------- | ---------------------------------------------- |
| C#         | `IMessage.SenderName`, `IMessage.SenderObject`       | `IMessage<TSender>.Sender`                     |
| Python     | `Message.sender_name`, `Message.sender_object`       | `TypedMessage.sender`                          |
| TypeScript | `IMessage.senderName`, `IMessage.sender` (`unknown`) | `ITypedMessage<TSender>.sender`                |
| Swift      | `Message.senderName`, `Message.senderObject`         | concrete typed messages expose `sender`        |
| Rust       | `sender_name`, `sender_id`                           | enum variants retain the same numeric identity |

The diagnostic name typically equals the sender VM's `Name`. A
`CollectionChangedMessage` from a `CompositeVM` or `GroupVM` always carries the
container's `Name`; a plain collection or dictionary uses a flavor-defined name
(chapter 21 §2.4, ADR-0194). In the four
object-sender flavors, typed messages expose the canonical runtime sender as
`Sender`/`sender`. TypeScript also exposes that canonical member on its untyped
base. C#, Python, and Swift retain their legacy untyped base aliases for source
compatibility; adding a canonical member to those established base interfaces
is deferred to a future major (ADR-0054, ADR-0121).

Rust deliberately carries the VM's stable numeric `sender_id` instead of an
owned or borrowed runtime object. Its enum-based messages are not generic over
the sender type, and identity filters compare `sender_id`. This preserves the
same conceptual sender-identity contract without coupling a hot stream to
object ownership or lifetimes (ADR-0009, ADR-0120).

TypeScript exposes `sender` as its sole sender field as of v3.0.0, having
removed an earlier redundant untyped alias (ADR-0054). C#, Python, and Swift
retain the untyped base members shown in the table until their next major.
Concrete typed messages carry the same runtime instance through their canonical
`Sender`/`sender` member; Rust uses `sender_id`.

## 2. Concrete message types

This chapter defines two **core** concrete messages — the framework-wide
property-change and lifecycle-transition signals — that ship in every VMx
binary regardless of opt-in features. Both are immutable. Additional
domain-specific messages introduced in later spec versions
(`TreeStructureChangedMessage` per chapter 18, `FormRevertedMessage` per
chapter 20, and `CollectionChangedMessage` per chapter 21) follow the
same `IMessage` contract documented here and are specified in their
respective chapters.

### 2.1 `PropertyChangedMessage<TSender>`

Emitted when a property's setter assigns a new value (a value not equal to the
existing one). Carries:

```
PropertyChangedMessage<TSender> : IMessage<TSender>:
    PropertyName : string
```

`Status` and `IsConstructed` are computed lifecycle properties. A change of either
sends no `PropertyChangedMessage` on the hub. A `Status` transition sends
`ConstructionStatusChangedMessage` (§2.2), and both properties notify the VM's local
property-change channel only (chapter 05 §2.3).

C#, Python, and TypeScript ship a factory `Create(sender, senderName, propertyName)` (`create` in Python and TypeScript). Swift uses the initializer
`PropertyChangedMessage(sender:senderName:propertyName:)`. Rust uses a plain
struct with public `sender_id`, `sender_name`, and `property_name` fields,
wrapped in `Message::PropertyChanged`.

The `PropertyName` payload follows the emitting flavor's naming idiom per
ADR-0006 — `"IsValid"` (C#), `"is_valid"` (Python / Rust), `"isValid"`
(TypeScript / Swift). Subscribers filter with the idiomatic string of the flavor they are
written in (clarified in v2.5.0 via ADR-0037 after the TS and Swift flavors
were found emitting mixed casings).

### 2.2 `ConstructionStatusChangedMessage`

Emitted on every legal `Status` transition (see `02-lifecycle.md`). Carries:

```
ConstructionStatusChangedMessage : IMessage:
    Status : ConstructionStatus
```

C#, Python, and TypeScript ship a factory `Create(sender, senderName, status)`
(`create` in Python and TypeScript). Swift uses the initializer
`ConstructionStatusChangedMessage(sender:senderName:status:)`. Rust uses a
plain struct with public `sender_id`, `sender_name`, and `status` fields,
wrapped in `Message::ConstructionStatusChanged`.

## 3. The hub contract

`IMessageHub` exposes:

```
IMessageHub:
    Messages : IObservable<IMessage>   # Swift: Combine publisher; Rust: subscribe(closure)
    Send<TMessage : IMessage>(message: TMessage) : void

ITransactionalMessageHub : IMessageHub:
    Batch(transaction) : void
```

Rust has no message-hub trait: view-models and builders take the concrete
`MessageHub` (ADR-0318). A Rust consumer does not substitute its own hub
implementation; it records messages with `MessageHub::record` and observes or
forwards them with `subscribe`. The custom implementations that §3.3 mentions
exist in C#, Python, TypeScript and Swift.

### 3.1 Hot stream semantics

The hub is a **hot** stream (Rx in C#, Python, and TypeScript; Combine in
Swift; the VMx-owned stream in Rust):

- `Send` delivers to every current subscriber synchronously.
- A subscriber added after a `Send` call does NOT observe that message.
- There is no replay buffer.

### 3.2 Ordering

For a single producer (a single thread calling `Send` in sequence), every subscriber
observes the messages in send order (FIFO). Across producers (concurrent `Send`
calls), the hub MAY interleave but MUST preserve per-producer order: if producer P
sends `A` then `B`, no subscriber observes `B` before `A`.

### 3.3 Hub transactions and re-entrant delivery

A hub transaction is a synchronous scope that defers publication until its
outermost scope exits. It is exposed idiomatically in each flavor:

| Flavor     | API                             |
| ---------- | ------------------------------- |
| C#         | `hub.Batch(Action transaction)` |
| Python     | `with hub.batch(): ...`         |
| TypeScript | `hub.batch(() => { ... })`      |
| Swift      | `try hub.batch { ... }`         |
| Rust       | `hub.batch(closure)`            |

The transaction member is an additive capability (`ITransactionalMessageHub` /
`TransactionalMessageHubProto` / `ITransactionalMessageHub` /
`TransactionalMessageHubProtocol` as applicable), so adding it does not break
custom implementations of the established base hub contract. Every shipped
real and null hub implements the capability.

The contract is **lossless deferral**, not message coalescing:

1. Every `Send` inside a transaction appends its message to a hub-wide FIFO
   queue. No message is merged, replaced, or dropped.
1. Nested transactions flatten. Only exit from the outermost scope starts
   delivery.
1. Each queued message is delivered exactly once, in queue order, after the
   outermost scope exits.
1. If the transaction body raises, already-queued messages are still drained
   before the original error is rethrown. The body error takes precedence over
   a diagnostic raised while draining.
1. A subscriber MAY call `Send`. That message appends to the same queue and is
   delivered by the current iterative drain after the in-flight message has
   reached its current subscribers. Delivery MUST NOT recurse on the call
   stack.
1. Disposing the hub during a transaction drops the undelivered queue; §3.8
   states the rest of hub disposal. A `Batch` on a disposed hub, or on a hub
   whose disposal is requested, runs its body. The body holds no scope that
   another call waits for (ADR-0184).

Outside a transaction, an ordinary top-level `Send` remains hot and
synchronous: it drains its message (and any finite re-entrant descendants)
before returning. A re-entrant `Send` itself returns after enqueueing; the
outermost `Send` does not return until the shared queue is empty.

Development builds MUST bound a single drain cycle at 10,000 deliveries. When
a drain cycle has delivered 10,000 messages and messages are still pending, the
hub abandons the pending queue and emits a loud overflow diagnostic that names
the queued message types (ADR-0082 §2.4, `HUB-014`). This is a cycle detector,
not a production limit: optimized/release configurations MUST disable or
compile out the bound by default, unless a hub is built with development
diagnostics on (below), and continue the correctness-preserving iterative drain
without dropping a finite message sequence. The Swift flavor reports through its development
diagnostic hook because its established `send` surface is non-throwing; the
other flavors raise/panic idiomatically.

TypeScript enables the bound automatically in Node development/test processes.
Browser hosts opt in with
`new MessageHub({ developmentDiagnostics: true })` because the web platform
has no standard development-mode flag; the browser default is unbounded so a
production bundle cannot accidentally truncate a valid finite transaction.

Python enables the bound only under `python -X dev` (`sys.flags.dev_mode`, or
`PYTHONDEVMODE=1`), because an interpreter run without `-O` is not a
development build. A default run, with or without `-O`, is unbounded. A hub
built with `development_diagnostics=True` enables the bound, and one built with
`development_diagnostics=False` disables it, under any interpreter mode
(ADR-0256).

C#, Swift and Rust apply the bound in a development build by default (C#
`DEBUG`, Swift `DEBUG`, Rust `debug_assertions`). A hub built with development
diagnostics on applies the bound in any build, and one built with them off
applies no bound in any build (ADR-0317). Swift traps, in every build, when an
enabled bound overflows on a hub without a diagnostic handler.

### 3.4 Subscriber resilience

A subscriber whose handler raises follows §3.6: the delivery still reaches the
other subscribers, the raising subscriber stays attached and receives later
messages, and the failure takes the stream-fed route of §3.6, so it never
reaches the caller of `Send` (ADR-0191, ADR-0268).

If a subscriber disposes its subscription during the delivery of a message (e.g.,
the handler calls `subscription.Dispose()`), the in-flight dispatch of *that* message
completes normally for the subscriber; subsequent messages are not delivered to that
subscriber. Other subscribers are unaffected.

### 3.5 Multiplicity

A host application MAY create as many `IMessageHub` instances as it likes. The
common pattern is one hub per VM tree (per "screen" or "feature"); shared root hubs
across the whole app are also valid.

### 3.6 Subscriber failures on library channels (spec v3.30)

A subscriber can fail: it throws, raises or panics while it handles a delivery.
These rules apply to the hub and to the library channels below (ADR-0191):

- the hub `Messages` stream and the §7.1 and §7.2 helpers;
- `DerivedProperty.ValueChanged` and `DerivedProperty.Values` (chapter 15 §4.1, §4.3);
- `SearchableState.Filtered` and its recompute (chapter 06 §8.2);
- `ExpandableState.IsExpandedChanged` (chapter 05 §8);
- command `CanExecuteChanged` and the trigger subscriptions (chapter 04 §4);
- the local collection-change channels of the hub-publishing collections and
  of `CompositeVM` and `GroupVM`, and the dictionary's granular events
  (chapter 01 §1.4, chapter 21 §2.5);
- the granular, `Reset` and `Count` notifications of `ObservableList`, the
  dictionary's key views, and the C# `Count` and `Item[]` `PropertyChanged`
  handlers of the serviced collections (chapter 21 §2.5, §3.3, §4.6,
  ADR-0220);
- the `Reset` event, the `Items`, `CurrentToken` and `HasMore` property
  notifications, and the command re-signal of `TokenPagedComposition`, including
  its `PropertyChanged` handlers (chapter 21 §6.2, ADR-0239);
- `NotificationHub.Pending` (chapter 16 §2.3, ADR-0274).
- `TreeSelection.CurrentChanged` (chapter 18 §10.3, ADR-0277).
- `ChangeSet.Pending` (chapter 21 §10.3, ADR-0398).
- `SelectionSet.Changed` (chapter 21 §11.2, ADR-0398).
- `ChoiceState.CurrentChanged` (chapter 14 §5.2, ADR-0449).

Only these deliveries are *call-fed*:

- a mutation or disposal of a collection or container;
- the disposal of a `DerivedProperty`, `SearchableState` or `TreeSelection`;
- a `RaiseCanExecuteChanged` call;
- a `TreeSelection` `Select` or `Clear` call;
- a command disposal, with its final `CanExecuteChanged` (chapter 04 §5, §8.4);
- a `NotificationHub` `Post`, `Resolve` or `Dispose` call (chapter 16 §2.3);
- a `ChangeSet` mark or disposal, and a `SelectionSet` operation or disposal
  (chapter 21 §10.3, §11.2, ADR-0398);
- a token-paging load, refresh, `Restore` or `Reset`, with all of its notification
  steps (chapter 21 §6.2).

One exception: when the operation that ends a container's membership transaction
fails, a failure of a batch `Reset` deferred behind that transaction is
stream-fed. The operation's own failure is the one raised (chapter 06 §4.1,
chapter 07 §5, ADR-0408).

`ExpandableState` and `ChoiceState` disposal follow their own rules (chapter 05
§8.1, chapter 14 §5.5).

Every other delivery is *stream-fed*. This includes a hub `Send`, a source or
trigger emission, a debounce timer, a `SearchableState` term change, a
`search()` call (chapter 06 §8.2), an `ExpandableState` verb call (`Expand`,
`Collapse`, `ToggleExpansion`; chapter 05 §8.1), and a `ChoiceState` `Select`
call (chapter 14 §5.2).

The notifications that a run raises for itself when it starts are stream-fed too:
the `AsyncRelayCommand` execution-start `CanExecuteChanged` (chapter 04 §10.2), the
`AsyncResourceVM` `Loading` publication (chapter 23), and the `CanExecuteChanged` of
an outermost `FormVM` approval admission (chapter 20 §5.3). A failure there does not
stop the run, load or persister (ADR-0276). The call-fed `RaiseCanExecuteChanged`
call stays a consumer's call.

1. **Every subscriber.** A delivery MUST reach each subscriber that is attached
   when it starts, once, even when an earlier subscriber fails. Completion
   follows the same rule.
1. **No detach.** A failure MUST NOT detach the failing subscriber, another
   subscriber or the library's own source subscription. Later deliveries reach
   all of them. One exception: when a `SearchableState` constructor's
   post-subscribe reconciliation fails, the helper releases its subscription to
   the source-change signal before the failure reaches the caller (chapter 06
   §8.2, ADR-0232).
1. **State first.** The library commits the state that a delivery announces
   before it delivers. A failure does not roll that state back.
1. **Stream-fed route.** A stream-fed failure MUST NOT reach the upstream
   publisher. C# discards it, as the hub does. Python logs it with
   `logger.exception`, at level `ERROR` with `exc_info`, on a logger under the
   `vmx` namespace. The record carries the attribute `vmx_channel`, a stable name
   of the failing channel (ADR-0279). The message text is not a stable interface.
   TypeScript reports it through rxjs
   `config.onUnhandledError`. Rust catches the panic for each subscriber.
   Swift subscribers on these channels cannot fail.
1. **Call-fed route.** After the delivery and any hub send, C# and Python
   rethrow the first failure to the caller (ADR-0171). TypeScript, Swift and
   Rust use the stream-fed route, and the call returns normally.
1. **Consumer operators.** The rules cover a subscription made directly on a
   stream that the library returns. A subscription made through operators that
   the consumer adds follows the reactive library's own rules. For example,
   C# Rx disposes such a subscription when its callback throws.

These rules do not fix the order among the subscribers of one delivery. Only
`AggregateChangeStream` fixes it (chapter 21 §9.5). They do not cover other
`PropertyChanged` handlers, except the token-paging handlers named above.
They do not cover `AggregateChangeStream` subscriber failures (chapter 21
§9.5). A failing `DerivedProperty` transform or source follows chapter 15 §4.2.

### 3.7 Sender-keyed route (spec v3.30)

A library hub also offers a sender-keyed route (ADR-0323). For each message it
delivers the message only to the keyed subscribers of the message's sender, once,
with the same no-replay and failure rules as `Messages`. A subscription made through
the route is a *keyed subscription* of its sender, and its subscriber is a *keyed
subscriber*. A keyed subscriber added during a delivery does not receive that
message, as with `Messages`. An implementation may use one internal router on
`Messages`, in which case rule 5's attach and detach refer to it, or a per-sender lookup in
the hub's delivery, in which case rule 5's detach is the removal of the entry. Both give
the same observable behavior.
The route adds an entry point beside `Messages`; it changes neither the content
nor the order of `Messages`.

The entry point of each flavor is:

| Flavor     | Entry point                                                                                |
| ---------- | ------------------------------------------------------------------------------------------ |
| C#         | `MessagesFrom(this IMessageHub hub, object sender)`, an extension method                   |
| Python     | `MessageHub.messages_from(sender)`; `NullMessageHub.messages_from` returns an empty stream |
| TypeScript | optional `messagesFrom(sender)` on `IMessageHub`; `NullMessageHub` returns an empty stream |
| Swift      | `messages(from:)`, an extension method on `MessageHubProtocol`                             |
| Rust       | `subscribe_sender(sender_id, handler)` on `MessageHub`                                     |

A hub without the entry point keeps its contract. When a helper of §7 finds no
route on the hub, it filters `Messages` by the same sender rule. No hub interface
gains a required member.

1. **Delivery.** A keyed subscriber MUST receive each message whose sender is the
   identity it was keyed by, once, in the hub's order (§3.2). A message from
   another sender MUST run none of the subscriber's code.
1. **Identity.** The entry point MUST resolve the canonical ownership identity
   (chapter 09 §1, ADR-0233) once, when it is called. The router compares that
   identity with the sender of each message: `SenderObject` (C#), `sender_object`
   (Python), `sender` (TypeScript), `senderObject` (Swift) or `sender_id` (Rust).
   The Rust `sender_id` is already canonical.
1. **Order.** The order between keyed and unkeyed subscribers of one delivery is
   not fixed, as §3.6 already states for all subscribers.
1. **Hot and failure rules.** The route does not replay (§3.1): a subscriber added
   during a delivery does not receive that message. The route is a library channel
   of §3.6, and its failures take the stream-fed route of §3.6: a failing keyed
   subscriber stays attached and does not stop the others.
1. **Release.** When the last keyed subscription of a sender is disposed, the entry
   of that sender is removed. When no entry remains, the router detaches from the
   hub. A later keyed subscription attaches the router again.
1. **Completion.** When the hub is disposed, each keyed subscriber completes, as a
   `Messages` subscriber does. An entry-point call on a disposed hub behaves as a
   `Messages` subscription does on a disposed hub (in Rust, as `subscribe` does).
1. **Null hub.** A `NullMessageHub` route emits nothing.
1. **Helpers.** The helpers of §7.1, §7.2 and §7.4 subscribe through the route:
   `PropertyValueChangedMessagesFor`, each form of `whenPropertyChanged`, and
   `subscribeValue` (Rust `subscribe_value`). They keep their message-type and
   property-name filters. `Messages` and its order are unchanged.

### 3.8 Hub disposal

The concrete hub owns disposal: `MessageHub.Dispose()` in C#, `dispose()` in
Python, TypeScript and Swift, and `MessageHub::dispose()` in Rust. The
`IMessageHub` contract has no disposal member.

1. Disposal completes the `Messages` stream once, and each keyed subscriber of
   §3.7 completes with it. When several callers race to dispose the hub, exactly
   one performs the terminal work; every later disposal has no effect. In Rust,
   `subscribe` and `subscribe_sender` take no completion callback, and
   `subscribe_with_completion` runs its callback once.
1. Disposal drops the messages that are still queued. When a subscriber disposes
   the hub during a delivery, the hub delivers the current message to its
   remaining subscribers, the keyed ones included, and then completes the stream
   (ADR-0473).
1. After disposal, `Send` is a no-op: no subscriber receives the message.
1. A subscription made after disposal receives completion only (chapter 01 §4,
   ADR-0310).
1. A `Batch` on a disposed hub runs its body, and the body's sends are no-ops
   (§3.3 rule 6, ADR-0184).

A disposal during a transaction, a drain or a borrowed scope also follows §3.3
rule 6 and §4.2.

## 4. Threading

`Send` runs on the calling thread. Subscribers wishing to observe on a specific
thread/scheduler MUST apply `.ObserveOn(scheduler)` themselves (Swift:
`receive(on:)`; Rust: hand the work to a `Dispatcher` from the subscriber
closure). VMx does not impose
a scheduler choice on the hub.

The real hubs serialize a transaction and its drain. A producer on another
thread that calls `Send` while a transaction or drain is active waits, then
performs synchronous delivery on its own calling thread. This retains the
per-producer FIFO and calling-thread guarantees, including when the producer is
already inside an unrelated hub callback.

Shared-memory flavors MUST track the wait-for relationship between a producer
thread and a foreign hub's batch/drain owner. Only when another wait would close
a real dependency cycle may the operation avoid waiting: a send enqueues for
the active owner drain, and disposal records terminal intent for that owner to
finish. A cyclic cross-hub batch uses a borrowed scope: its body may enqueue,
but the target owner does not resume draining until the borrowed scope exits.
Normal and unrelated nested batches retain exclusive ownership. This narrow
cycle escape preserves liveness without weakening ordinary `HUB-013`
synchronous delivery (ADR-0119). The hub records these waits in the flavor's
single wait-for graph (§4.1), and an open borrowed scope is itself a wait-for
owner (§4.2). TypeScript has no shared-memory hub across workers; JavaScript
jobs using one hub are already serialized by the host event loop.

Chapter 11 §3 states on which thread a VM publishes `PropertyChangedMessage` and its
other notifications, and how a subscriber gets foreground delivery.

### 4.1 One wait-for graph per flavor (spec v3.30)

Each threaded flavor (C#, Python, Swift, and Rust) records every blocking wait
between VMx-owned resources in one process-wide wait-for graph (ADR-0172).
TypeScript is single-threaded and keeps no graph. The graph records these
waits. When a wait is refused, the operation takes the result in the last
column instead of blocking.

| Wait                                                                                    | Owner of the resource                        | Result of a refused wait                                                                                                                                                                                         |
| --------------------------------------------------------------------------------------- | -------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A hub `Send`, `Batch`, or `Dispose` waits for the hub's batch, drain, or borrowed scope | The batch owner, the drainer, or a borrower  | `Send` enqueues for the active drain, `Batch` enters a borrowed scope, and `Dispose` records terminal intent for the owner (§4, ADR-0119)                                                                        |
| A hub drainer with queued messages waits for a borrowed scope                           | A borrower                                   | The drainer releases the drain to the borrowed scope's exit (§4.2)                                                                                                                                               |
| A foreign lifecycle call waits for one lifecycle delivery                               | The thread that drains the VM's publications | The call enqueues and returns to that drainer (chapter 02 §2.4, ADR-0117)                                                                                                                                        |
| A lifecycle call waits for a transition that publishes its settled status               | The thread that committed the status         | The call raises the transition error of chapter 02 §2.1 (chapter 02 §2.4, ADR-0487)                                                                                                                              |
| A foreign `dispose()` waits for an admitted hook (its hook lease)                       | The thread that runs the hook                | Terminal cleanup is deferred to the hook's completion (chapter 02 §2.4, ADR-0126)                                                                                                                                |
| A cross-thread container disposal waits for a membership transaction                    | The transaction owner                        | Deferred terminal intent that the owner finishes (chapter 06 §4.2, ADR-0153)                                                                                                                                     |
| A structural operation waits for a child's ownership gate or lock                       | The thread whose transaction holds it        | The operation fails before mutation: `InvalidOperationException` in C#, `RuntimeError` in Python, and the container's attachment failure in Swift. Rust claims ownership without waiting, so it has no such wait |
| A `FormVM` call, settlement, or `Dispose()` waits for a form publication scope          | A thread that holds a scope on that form     | `SetModel` and deny are queued for the publisher, an approve call is admitted, a settlement opens its own scope, and `Dispose()` leaves the teardown to the publisher (chapter 20 §5.5, ADR-0176)                |
| A Rust `ObservableMultiDictionary` mutation waits for another thread's delivery         | The thread that delivers the changes         | The mutation commits and queues its change for that thread, which delivers it in commit order (chapter 21 §4.2, ADR-0208)                                                                                        |
| A Rust `ValueStream` send or `dispose()` waits for another thread's delivery            | The thread that drains the stream            | The call returns without waiting. The value or terminal stays queued, and the drainer delivers it in order (ADR-0209)                                                                                            |
| A notification-hub `Post`, `Resolve` or `Dispose` waits for a snapshot                  | The hub's drainer                            | The call returns without waiting. Its snapshot stays queued, and the drainer delivers it in order (ADR-0280)                                                                                                     |
| A Rust `DerivedProperty::recompute` waits for another thread's recompute gate           | The thread that holds the gate               | The call runs its transform at once, without the gate. Its result is discarded if another commit lands after its snapshot (ADR-0209)                                                                             |
| A Rust serviced collection mutation waits for another thread's delivery                 | The thread that delivers the changes         | The mutation commits and queues its change for that thread, which delivers it in commit order (chapter 21 §2.13, ADR-0260). A panic that escapes the drain can leave the change unnotified.                      |
| A Rust `TokenPagedComposition` load or refresh waits for another commit                 | The thread that holds the commit             | The commit is discarded: nothing is stored or published, and the call returns (chapter 21 §6, ADR-0260)                                                                                                          |
| A Rust `TokenPagedComposition` `restore` or `reset` waits for another commit            | The thread that holds the commit             | The call commits and publishes at once, beside the other commit, and a `dispose()` waits for both (chapter 21 §6.2, ADR-0454)                                                                                    |
| A Rust `TokenPagedComposition` `dispose()` waits for another commit or disposal         | The thread that holds the commit             | The call records the dispose request and returns, and the commit ends the pager and publishes nothing further (ADR-0260)                                                                                         |
| A Rust `TokenPagedComposition` `load_next()` or `refresh()` joins its worker            | The worker that the join's edge names        | The call returns without joining. The worker runs on, and its commit follows the row above (ADR-0260)                                                                                                            |
| A Rust `HierarchicalVm` children materialization waits for another thread               | The thread that runs the children factory    | `try_children` returns the structural overlap error, and `children` panics with it (ADR-0260)                                                                                                                    |

1. **One graph.** A wait that would close a cycle across any mix of these
   waits is refused. A wait that closes no cycle blocks as before. No flavor
   keeps a second graph for one family of waits. A Rust status publication is
   a hub send, so the hub row covers it.
1. **Edges per resource instance.** An edge names the waiting thread, the
   resource instance it waits for, and the thread that owns that resource. The
   resource instance is one hub, one notification-hub snapshot delivery, one
   lifecycle delivery, one transition that publishes its settled status,
   one hook lease, one
   container's membership transaction, one ownership gate or lock object, one
   form's publication scope, one Rust dictionary's delivery, one Rust stream
   value or terminal delivery, one Rust recompute gate, one Rust serviced
   collection's delivery, one Rust token pager's commit and dispose lifecycle,
   one Rust command execution (the worker that a join waits for), or one Rust
   hierarchy node's children materialization.
   An edge is never keyed by VM identity: a container that is also a child has
   a membership transaction and an ownership gate, and they are two resources.
   A waiting thread has at most one edge. A wait with several possible owners
   names one: the batch owner, then the drainer, then a borrower other than
   the caller.
1. **Live cycles only.** A cycle counts only when every owner on it still holds
   its resource at the time of the check. The check and the new edge are one
   atomic step under the graph's own lock. That lock is a leaf: a thread that
   holds it takes no other lock and runs no consumer code.
1. **Release before wake.** The thread that ends a wait removes the edges, and
   the ownership records, that name it as the owner of that resource before it
   wakes the waiters. This applies when a thread finishes a hook, delivers a
   publication, ends a transition, ends a membership transaction,
   releases an ownership gate,
   ends a batch, releases a drain, delivers a notification-hub snapshot, closes
   its outermost form publication
   scope, ends a Rust dictionary delivery, delivers a Rust stream value or
   terminal, releases a Rust recompute gate, ends a Rust serviced delivery,
   ends a Rust token pager commit or disposal, ends a Rust children
   materialization, and when a borrower ends or partially exits its borrowed
   scopes. A joiner that waits for a Rust command worker removes its edge when
   the join returns, and the worker has no wait left when it ends. A
   woken waiter that must still wait records its wait
   again. A stale edge never makes an operation take its refused-wait result,
   and a released owner never keeps a waiter blocked.

### 4.2 Borrowed batch scopes (spec v3.30)

A borrowed scope (§4) is open from the start of a cyclic batch's body to its
exit. These rules apply in every threaded flavor (ADR-0172).

1. **A wait-for owner.** A thread with an open borrowed scope owns the hub
   with the batch owner and the drainer. A wait on the hub for a borrowed scope
   records an edge to a borrower (§4.1). When a borrower exits its last
   borrowed scope while other borrowers remain, the waiters wake.
1. **Empty queue.** A drainer whose queue is empty does not wait for a
   borrowed scope. It releases the drain and returns. The exit of the last
   borrowed scope drains what the bodies enqueued. This is not an escape: the
   drainer's outermost `Send` returns with an empty queue (§3.3).
1. **Borrower calls.** A borrower's own `Send`, `Batch`, and `Dispose` on the
   hub it borrowed do not wait. `Send` enqueues for the drain at the borrowed
   scope's exit. `Batch` nests another borrowed scope while no disposal is
   requested. After a disposal is requested, the body runs with no new scope
   (§3.3, ADR-0184). `Dispose` records terminal intent. The last of the batch
   owner, the drainer, and the borrowers to release the hub finishes the
   disposal. A drainer stops waiting for borrowed scopes once a disposal is
   requested, so its wait never holds a disposal open. A drain that is still
   delivering a message when the other owners exit finishes the disposal at its
   end.
1. **No callback-context escape.** A wait does not change because the caller
   is inside a hub callback. A `Send` to a hub with an open borrowed scope
   waits for it, and enqueues without waiting only when its wait is refused
   (§4.1, `HUB-013`).
1. **A drainer with queued messages (limitation).** A drainer with queued
   messages waits until no borrowed scope is open. A borrower can already
   wait, directly or through other threads, for that drainer. Then the wait
   that closes the cycle is refused. When the borrower's wait closes it, the
   borrower takes the result of its own operation (§4.1). When the drainer's
   wait closes it, the drainer releases the drain and returns, with its
   messages still queued. The thread that exits the last borrowed scope
   delivers them in FIFO order before that exit returns. The observable result
   is as follows. The drainer's outermost `Send` or batch returns before those
   messages reach subscribers, and they are delivered on the borrower's
   thread. This is the one case where an outermost `Send` returns with a
   non-empty queue (§3.3, `HUB-010`). Per-producer FIFO order (§3.2) still
   holds.

## 5. Fixture

`fixtures/message-ordering.json` encodes the four scenarios that the `HUB-NNN`
conformance tests load:

- `single-producer-fifo`: 3 messages → 3 observations, same order.
- `late-subscribe-no-replay`: pre-subscribe sends are not observed.
- `multiple-subscribers-same-message`: every subscriber observes every post-subscribe
  message.
- `unsubscribe-during-emit`: a subscriber disposing during delivery does not crash.

## 6. Null variant — `NullMessageHub` (spec v2.0)

Every service contract in VMx has a **null-object** variant per ADR-0017. For
`IMessageHub`, the variant is `NullMessageHub`:

- `Send<TMessage>(message)` is a no-op. Calling it has no effect, raises
  nothing, returns immediately.
- The transaction API executes its body immediately and propagates its error,
  while all sends made through the null hub remain no-ops.
- `Messages` returns the empty observable (`Observable.Empty<IMessage>()` in
  C#, `reactivex.empty()` in Python, `EMPTY` in TypeScript,
  `Empty<...>(completeImmediately: true).eraseToAnyPublisher()` in Swift).
  It completes immediately upon subscription and emits no values. Rust
  `NullMessageHub::hub()` returns a new, already-disposed `MessageHub` on each
  call; sends to it are no-ops and it delivers nothing.

`NullMessageHub` is safe to share across consumers; it holds no state. Typical
uses: a default for a VM whose hub is genuinely irrelevant; a placeholder in
tests; a stand-in when the hub injection chain is being torn down.

The null variant is conformance-tested by `NULL-001`.

## 7. Subscription helpers

C#, Python, TypeScript and Swift ship two small helpers over the hub for the most
common cross-VM subscription pattern: observing one property of one *specific*
sender. §7.1 emits the property *value*, and §7.2 the matching *message*. The
helpers of §7.1, §7.2 and §7.4 subscribe through the sender-keyed route of §3.7
(ADR-0323). §7.3 adds raw-message predicates in TypeScript only, and §7.5 a filter
by message class in Python only. For a value stream of one VM's property that does
not use the hub, see chapter 05 §2.4.

Sections 7.1 to 7.3 and 7.5 are **informative**: they carry no conformance ID for
their behavior, because the underlying `Messages` stream (§3) is the
conformance-tested contract (ADR-0032). The one exception is the sender rule of
§7.1 and §7.2, which `FWD-007` tests (ADR-0233). Section 7.4 defines the normative
`subscribeValue` behavior (`SUBV-001` to `SUBV-004`), which all five flavors ship.
Rust ships no helper of §7.1 to §7.3 or §7.5. Rust consumers use
`MessageHub::subscribe_sender`, `MessageHub::subscribe_value` or
`MessageHub::subscribe`.

### 7.1 `PropertyValueChangedMessagesFor` — project the value (spec v2.1)

Instead of filtering the full message stream and projecting the property value
manually, this helper returns `IObservable<TProperty>` (or equivalent) directly by:

1. Filtering `Messages` to `PropertyChangedMessage` instances whose sender is the
   canonical ownership identity of the given object and whose `PropertyName` matches.
   The canonical ownership identity is defined in chapter 09 §1. An object that is
   not a VM is its own identity (ADR-0233).
1. Snapshotting the current property value from the sender at delivery time.

Per-flavor names and shapes:

| Flavor     | Name                                  | Entry point                             |
| ---------- | ------------------------------------- | --------------------------------------- |
| C#         | `PropertyValueChangedMessagesFor`     | Extension method on `IMessageHub`       |
| Python     | `property_value_changed_messages_for` | Module-level function in `vmx.messages` |
| TypeScript | `propertyValueChangedMessagesFor`     | Named export from `src/messages`        |
| Swift      | `propertyValueChangedMessagesFor`     | Method on `MessageHubProtocol`          |

Rust ships no message-stream helper; consumers use `MessageHub::subscribe_value`
for a selected value, or `MessageHub::subscribe` with the
`Message::PropertyChanged` variant. See ADR-0032 for the rationale and full per-flavor signature table.

### 7.2 `whenPropertyChanged` — observe the message (spec v3)

`whenPropertyChanged(hub, sender, propertyName)` is the **canonical typed primitive
for a cross-VM subscription**. It returns the stream of `PropertyChangedMessage`
events published to `hub` by a *specific* `sender` for a *specific* property,
replacing the hand-wired filter —
`Messages.OfType<PropertyChangedMessage<…>>().Where(m => ReferenceEquals(m.SenderObject, sender) && m.PropertyName == p)`
— that flagship apps otherwise copy-paste into every binding (ADR-0050). The helper:

1. Filters `Messages` to `PropertyChangedMessage` instances whose runtime sender is
   reference-equal (identity) to the canonical ownership identity of `sender`
   (chapter 09 §1, ADR-0233) and whose `PropertyName` equals `propertyName` by exact
   string match (idiomatic-cased per ADR-0006 — the subscriber passes the property
   name in its own flavor's idiom). A forwarding decorator therefore matches the
   messages of the VM it wraps, through any number of decorator layers (`FWD-007`).
1. Emits the matching **message** itself (not the projected value), so the subscriber
   may read whatever state it needs from the sender at delivery time. Prefer §7.1
   when only the property value is wanted.

The C# helper matches across the covariant `IPropertyChangedMessage<TSender>`, so a
message published under any concrete sender generic argument is captured; sender
identity is always compared by reference, never by value. Null arguments raise.

**Several names (spec v3.30, ADR-0160).** A multi-name form takes several
property names for the same `sender`, for example
`whenPropertyChanged(hub, chart, ["plot", "range"])`. It keeps the single-name
rules for sender identity, exact name match and flavor-idiom names. In
addition:

1. A message matches when its `PropertyName` equals any of the given names.
1. Each subscription to the result makes one subscription to `Messages`.
   Disposing that subscription stops every name.
1. Each matching message is emitted once, in hub order. A name that appears
   more than once in the list does not emit a message twice.
1. The names are copied when the helper is called. A later change to the
   caller's list has no effect.
1. At least one name is required. A call with none is rejected with the
   flavor's argument error, or it does not compile.
1. A single-name call behaves as before.

Per-flavor names and shapes:

| Flavor     | Name                    | Entry point                             | Multi-name form                                                                              | No names                       |
| ---------- | ----------------------- | --------------------------------------- | -------------------------------------------------------------------------------------------- | ------------------------------ |
| C#         | `WhenPropertyChanged`   | Extension method on `IMessageHub`       | `params string[] propertyNames` overload                                                     | `ArgumentException`            |
| Python     | `when_property_changed` | Module-level function in `vmx.messages` | `property_name, *property_names` (pass `*names` for a list)                                  | `TypeError` (missing argument) |
| TypeScript | `whenPropertyChanged`   | Named export from `src/messages`        | `propertyName: string \| readonly string[]`; a first overload takes `keyof` names (ADR-0344) | `RangeError`                   |
| Swift      | `whenPropertyChanged`   | Method on `MessageHubProtocol`          | `String, String, String...` overload (two or more names)                                     | Does not compile               |

Like §7.1 the helper is informative, and so is its multi-name form, apart from the
sender rule of rule 1, which `FWD-007` tests (ADR-0233). The four flavors that ship
this convenience helper cover both with a unit test (`WhenPropertyChangedTests` /
`test_when_property_changed` / `whenPropertyChanged.test.ts` / `PropertyChangedTests`
in Swift). Rust consumers use `MessageHub::subscribe` with the `Message::PropertyChanged`
variant directly, for one name or several. See ADR-0050
for the rationale and ADR-0160 for the multi-name form.

### 7.3 TypeScript raw-message predicates (informative, spec v3.14)

TypeScript additionally exports `isPropertyChanged`, `isCollectionChanged`,
`isConstructionStatusChanged` and `isTreeStructureChanged` for narrowing mixed
raw `IMessage` arrays or streams to the corresponding existing concrete message
classes. Each predicate classifies by class, then by shape, so a message from a
second copy of the package still matches. `isTreeStructureChanged` matches the
shape of ADR-0163. The other three match an object whose own enumerable keys are
exactly the fields of their class, with a string `senderName`: `isPropertyChanged`
needs a string `propertyName`; `isCollectionChanged` needs an `action` of `add`,
`remove`, `replace`, `move` or `reset`, array `newItems` and `oldItems`, and integer
`index`, `oldIndex` and `newIndex`; `isConstructionStatusChanged` needs a `status`
that is a `ConstructionStatus` value. Optional
constraint objects select the existing sender/source and family-specific fields;
the unary forms can be passed directly to `Array.filter` or RxJS `filter`.
Generic sender narrowing requires a supplied sender that is checked by identity;
property-only constraints retain `unknown`. Collection predicates always narrow
payloads to `unknown`, because public message factories accept sender and item
types independently and source identity therefore cannot prove the payload
generic. Constraint fields use own-property presence, so an explicitly supplied
`undefined` value is compared exactly while an omitted field is ignored.

These predicates classify existing message objects without changing message
semantics, delivery, ordering, lifecycle, or payloads. They are TypeScript-only
type ergonomics under ADR-0006, add no conformance ID, and create no API
requirement for the other flavors. Existing §7.1 and §7.2 helpers remain the
higher-level choices when the hub, sender, and property are already known. See
ADR-0094 for the exact matching and overload decisions, ADR-0163 for the tree
predicate, and ADR-0342 for the shape rules of the other three.

### 7.4 `subscribeValue` — imperative selected-state bridge

`subscribeValue` observes selected state from one fixed VM and delivers it to an
imperative consumer without a render loop. The language-neutral shape is
`subscribeValue(source, selector, callback, options?) -> teardown handle`:

- `source` is one fixed VM with an injected message hub. Rust expresses the same
  identity as `hub + sender_id` because Rust messages are ID-based.
- `selector` maps the source's current state to `TValue`.
- `callback` receives `(current, previous)`.
- Options provide custom equality and `fireImmediately`.
- The result is the flavor's established subscription or disposable type.

The exact idiomatic entry points are:

| Flavor     | Shape                                                                                                           |
| ---------- | --------------------------------------------------------------------------------------------------------------- |
| C#         | `source.SubscribeValue(selector, callback, equalityComparer?, fireImmediately?)`                                |
| Python     | `subscribe_value(source, selector, callback, *, equality=None, fire_immediately=False)`                         |
| TypeScript | `subscribeValue(source, selector, callback, { equality?, fireImmediately? })`                                   |
| Swift      | `subscribeValue(source, selector:, callback:, isEqual:, fireImmediately:)` plus an `Equatable` default overload |
| Rust       | `hub.subscribe_value(sender_id, selector, callback, options)` with a default-`PartialEq` convenience shape      |

Setup and delivery follow this state machine exactly:

```text
initial = selector(source)
if fireImmediately: callback(initial, initial)
current = initial
on each property message whose sender is the canonical ownership identity of source:
    next = selector(source)
    if equality(current, next): stop this delivery
    previous = current
    current = next
    callback(current, previous)
```

Setup is synchronous. Arguments are validated where the flavor normally does
so, and the initial selector is evaluated exactly once. When requested, the
immediate callback runs before hub attachment. A mutation performed by that
callback is therefore not replayed; consumers treat it as initial
synchronization rather than a mutation hook. Setup is not an atomic transaction
with unrelated concurrent producers.

C#, Python, TypeScript, and Swift accept only `PropertyChangedMessage` events
whose sender is the canonical ownership identity of `source` (chapter 09 §1,
ADR-0233, `FWD-007`). A forwarding decorator through any number of layers therefore
receives the messages of the VM it wraps. Rust accepts only the property
message variant for which `message.sender_id == sender_id` on the supplied hub.
Messages from other senders and non-property message families do not evaluate
the selector.

Default equality is idiomatic:

| Flavor     | Default equality                     |
| ---------- | ------------------------------------ |
| C#         | `EqualityComparer<TValue>.Default`   |
| Python     | `==`                                 |
| TypeScript | `Object.is`                          |
| Swift      | `==` on the `Equatable` overload     |
| Rust       | `PartialEq` on the convenience shape |

Every flavor also accepts custom equality; Swift and Rust expose a
custom-comparator shape that does not require the default equality constraint.
The selector is evaluated at most once per matching message. Equality is
evaluated exactly once after the selector returns successfully, and zero times
if the selector fails.

An initial-selector or immediate-callback failure propagates synchronously and
no subscription is attached. A delivery-time selector, equality, or callback
failure follows the flavor's existing HUB-007 subscriber-error route and cannot
break the hub or another subscriber. The baseline is updated before a delivery
callback, so callback failure does not roll it back.

Swift selectors and callbacks may throw and are isolated by
`MessageHubProtocol.subscribe`; Rust panics are isolated by the hub. The other
flavors retain their existing observer boundaries.

Updating the baseline before invoking the callback also defines re-entrancy. If
the callback changes the source, the hub's existing iterative FIFO drain reaches
that message after the current callback and compares it with the newest
baseline. A batch remains lossless: the helper examines every delivered matching
property message, but the selector reads state at delivery time. When several
queued messages all observe the same final selected value, equality naturally
reduces them to one callback; this is not message coalescing.

Disposing, cancelling, or unsubscribing the returned handle is idempotent under
the flavor's established subscription contract. No later message invokes the
selector, equality, or callback. Disposal during a callback does not abort that
callback, but prevents subsequent queued or re-entrant messages from reaching
the subscription. The helper is not automatically registered as a resource of
the observed VM; the imperative consumer owns its lifetime.

The bridge does not perform dependency tracking, dynamic collection-member
fan-in, or automatic resubscription. Use `AggregateChangeStream` (ADR-0098) for
dynamic membership; see ADR-0095 for the fixed-source bridge.

### 7.5 Python `messages_of` — typed stream of one message class (informative, spec v3.30)

Python additionally exports `messages_of(hub, message_type)` from `vmx.messages`
and `vmx`. It returns the hub's `messages` stream filtered to the instances of
`message_type`, including subclasses, in hub order, typed as
`Observable[message_type]`. It changes no message semantics, delivery, ordering or
lifecycle, adds no conformance ID, and creates no API requirement for the other
flavors, which narrow the stream with their own idiom:

| Flavor     | Stream of one message class                        |
| ---------- | -------------------------------------------------- |
| C#         | `hub.Messages.OfType<T>()`                         |
| Python     | `messages_of(hub, T)`                              |
| TypeScript | a type guard in RxJS `filter`                      |
| Swift      | `hub.messages.compactMap { $0 as? T }`             |
| Rust       | none; `Message::Custom` carries only a name (#673) |

See ADR-0347.

## 8. Conformance

Chapter 12 §4 holds the `HUB` IDs, §5 the `PROP` and `SUBV` IDs, §11 the `FWD` IDs,
§16 the `NULL` IDs, and §30 the `DISP` IDs. The table maps each ID to the rules of
this chapter, and chapter 12 states the behavior of each ID.

| IDs                             | Rules                                         |
| ------------------------------- | --------------------------------------------- |
| `HUB-001`, `HUB-002`, `HUB-005` | §3.1 hot stream semantics                     |
| `HUB-003`                       | §3.2 ordering                                 |
| `HUB-004`                       | §3.4 subscriber resilience                    |
| `HUB-007`                       | §3.6 subscriber failures (ADR-0191)           |
| `HUB-006`                       | §5 fixture (`fixtures/message-ordering.json`) |
| `HUB-008`..`HUB-013`            | §3.3 hub transactions and re-entrant delivery |
| `HUB-014`                       | §3.3 development drain bound (ADR-0268)       |
| `HUB-015`                       | §3.3 per-hub development drain bound switch   |
| `HUB-016`, `HUB-017`            | §3.7 sender-keyed route (ADR-0323)            |
| `PROP-001`..`PROP-004`          | §2.1 `PropertyChangedMessage<TSender>`        |
| `SUBV-001`..`SUBV-004`          | §7.4 `subscribeValue`                         |
| `FWD-007`                       | §7.1, §7.2 sender rule and §7.4 (ADR-0233)    |
| `NULL-001`                      | §6 `NullMessageHub`                           |
| `NULL-003`                      | §6 and chapter 11 §5 paired null variants     |
| `HUB-018`, `DISP-003`           | §3.8 hub disposal (ADR-0473, ADR-0084)        |
