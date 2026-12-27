# 16 — Notifications (sub-package)

The notifications sub-package provides a UI-agnostic, async notification /
confirmation hub. It is **opt-in**: the core `vmx` package does not depend on
it, and each flavor reaches it through the distribution shape below.

Per ADR-0013, the distribution shape is per-flavor:

- **C#**: separate assembly `VMx.Notifications` (depends on `VMx`)
- **Python**: subpackage `vmx.notifications` (same distribution as `vmx`)
- **TypeScript**: subpath export `@thekaveh/vmx/notifications` (same package
  as `@thekaveh/vmx`)
- **Swift**: the `Notifications` directory of the single `VMx` module;
  `import VMx` reaches the types (ADR-0063 §2.2)
- **Rust**: the `notifications` Cargo feature of `vmx-rs`, on by default,
  using the VMx-owned hot-stream and executor-neutral completion facades. The
  types are re-exported at the crate root. The opt-in is the feature, which
  `default` enables, so no explicit import path is needed. A dependency with
  `default-features = false` builds the core without it (ADR-0211).

The asymmetry preserves "opt-in, no core surface impact" without forcing a
TypeScript monorepo restructure.

## 1. Primitives

### 1.1 `NotificationType`

An enum with three members:

| Value          | Intent                                         |
| -------------- | ---------------------------------------------- |
| `Error`        | Something failed; user attention required.     |
| `Notification` | Informational; user acknowledgement is enough. |
| `Confirmation` | A decision is required (Approve/Reject).       |

### 1.2 `NotificationReaction`

An enum with three members:

| Value     | Meaning                                              |
| --------- | ---------------------------------------------------- |
| `Pending` | Default; the notification has not been resolved yet. |
| `Approve` | User accepted / acknowledged the notification.       |
| `Reject`  | User declined the notification.                      |

### 1.3 `Notification`

An immutable value object:

```
Notification:
    Type    : NotificationType
    Message : string
```

Notifications are identity-distinct: two `Notification` values with identical
`Type` and `Message` are still different instances (one user's posting can be
queued and resolved independently of another's).

## 2. `INotificationHub` contract

```
INotificationHub:
    Post(notification: Notification) : Task<NotificationReaction>
    Resolve(notification: Notification, reaction: NotificationReaction) : void
    Pending : Observable<list<Notification>>       # current pending list (BehaviorSubject-like)
```

Rust represents `Task<T>` with `AsyncValue<T>`, a cloneable completion handle
that implements `Future<Output = T>` and also offers blocking `wait()` for hosts
without an async runtime. `Post` MUST return an unresolved handle and resolve it
only from `Resolve` or hub disposal; reading the current `Pending` reaction is
not an awaitable implementation (ADR-0106).

Rust splits `Post` into three inherent methods on `NotificationHub`.
`post(kind, message)` creates and posts a notification and returns the
`Notification`. `post_notification(notification)` posts an existing value and
returns its `NotificationWaiter`. `post_with_waiter(kind, message)` returns
both. `resolve` takes the notification id. `pending()` returns the current
snapshot, and `pending_stream()` returns the replaying stream.
`pending_changed()` returns the `MessageStream` that publishes each committed
pending-list change (§2.3). The hub keeps no history of committed snapshots. The deprecated `pending_snapshots()` always
returns an empty list; a caller subscribes to `pending_stream()` instead
(ADR-0211). The public trait `NotificationHubApi` declares
`post_notification`, `resolve`, `pending` and `pending_stream`, and
`NotificationHub` and `NullNotificationHub` both implement it.

Swift `post(_:)` is `async` and returns the reaction. Swift also declares
`postWithoutWaiting(_:)` on `NotificationHubProtocol`. It adds the notification
to the pending list and enqueues the new `Pending` snapshot before it returns,
and the caller gets no reaction. A later `resolve` removes it, and an `async`
`post` of the same instance joins it as a waiter. A call for a notification that
is already pending, or a call after dispose, does nothing (ADR-0300).

### 2.1 `Post` semantics

- Adds `notification` to the pending list.
- Emits a new `Pending` value (the updated list).
- Returns an awaitable that completes when `Resolve(notification, …)` is
  called for this exact instance. The completed value is the
  `NotificationReaction` passed to `Resolve`.
- A caller MAY post from synchronous code. `Post` needs no running event loop
  or async runtime on the calling thread, and the notification is in the
  pending list when the call returns. Swift meets this with
  `postWithoutWaiting(_:)`; Python returns a `NotificationFuture` that can be
  awaited or read with `result(timeout)` (ADR-0406).
- Posting the same `notification` instance while it is still pending adds no
  entry to the pending list and emits no `Pending` value. The call returns an
  awaitable that completes, like the first one, with the reaction of the one
  `Resolve` call (`NOTIF-028`, ADR-0499). Callers wanting two independent
  posts MUST construct two `Notification` instances (see the
  identity-distinctness rule above).

### 2.2 `Resolve` semantics

- Removes `notification` from the pending list.
- Emits a new `Pending` value.
- Completes the awaitable returned by the original `Post` call with the
  given `NotificationReaction`.
- Resolving a notification that is not in the pending list is a no-op (it
  was already resolved or never posted).

### 2.3 `Pending`

- A hot observable that emits the current pending list whenever it changes.
- New subscribers immediately receive the current snapshot (BehaviorSubject-like).
- Implementations MAY emit an immutable copy of the list, or a stable
  reference; consumers MUST NOT mutate the emitted list.
- Dispose sends no snapshot of its own. Snapshots queued before dispose are
  delivered in order, and then `Pending` completes once (§2.4).
- A subscription made after `dispose` returns receives completion only. It
  receives no snapshot and no error, and the subscribe call does not raise. A
  subscription that races a dispose on another thread MAY first receive the
  current snapshot (ADR-0197). Rust applies both rules to `pending_stream()`.
  Rust dispose also sends no `pending` message on `pending_changed()`.
- A failing `Pending` subscriber follows chapter 03 §3.6: every subscriber
  receives each snapshot, and the hub still delivers every queued snapshot in
  order. A caller that waits for the drainer raises only the failure of its own
  snapshot (ADR-0274).
- `Post`, `Resolve` and `Dispose` are call-fed (chapter 03 §3.6, ADR-0278): C#
  and Python rethrow the first `Pending` subscriber failure after the hub has
  committed the change and completed its waiters.
- Swift `postWithoutWaiting(_:)` does nothing.

### 2.4 Hub disposal

Every flavor follows these rules (ADR-0037, ADR-0197):

- Disposing the hub resolves every in-flight `Post` awaitable with
  `NotificationReaction.Pending`.
- Disposal completes the `Pending` observable once, with no final snapshot
  (§2.3).
- After disposal, a `Post` call returns an immediately-`Pending` result and
  enqueues nothing, and a `Resolve` call is a no-op.
- A second dispose has no effect.

A call on another thread that waits for the drainer joins the wait-for graph (chapter
03 §4.1). When the wait is refused, the call returns at once and its snapshot is
delivered later, in order (ADR-0280).

## 3. Null variant — `NullNotificationHub`

Per the convention from ADR-0017, `NullNotificationHub` is the null-object
variant:

- `Post(notification)` works from any thread, with no running loop, and returns
  a task that completes with `Approve` immediately.
- `Resolve(notification, reaction)` is a no-op.
- `Pending` is an observable that emits the empty list once and completes.

Rust `NullNotificationHub` implements `NotificationHubApi`, so it replaces
`NotificationHub` wherever a caller takes that trait, such as `make_confirm`.
Its `resolve` has no effect, and its `pending()` is always empty.
`NotificationVm` and `ConfirmationVm` keep the concrete `NotificationHub`,
because they read its record of each resolution and reaction (ADR-0211).

## 4. Bridging command decorators

The notifications package MUST also expose a small helper that adapts an
`INotificationHub` confirmation flow to the `ConfirmDelegate` shape used by
`ConfirmationDecoratorCommand` (see chapter 04 §8.3):

```
make_confirm(hub: INotificationHub, prompt: string) -> Func<Task<bool>>
```

The helper posts a `Notification(Confirmation, prompt)`, awaits resolution,
and returns `true` iff the resolution is `Approve`. This is the canonical
way to wire a UI-driven confirmation gate through the notification hub.

## 5. Distinction from `IDialogService`

`INotificationHub` carries **in-app, non-modal** notifications: toast and
banner messages, and confirmation prompts that the application renders in its
own UI (`NotificationVM`, `ConfirmationVM`). `Post` gives the caller an
awaitable reaction (in Rust, `post_notification` returns a `NotificationWaiter`),
so a caller can await the user's reaction, and an informational post can be
left unawaited. The hub is hot: subscribers see messages as they happen.

`IDialogService` (chapter 19) is for **modal** host interactions where the
consumer awaits a user response (file pick, confirm Yes/No, severity-tagged
notify). The dialog service is request/response.

A confirmation that the application shows in its own notification UI goes
through the hub: post a `Confirmation` notification, or use `make_confirm`
(§4) to gate a command. A confirmation that must block the host with a modal
dialog goes through `IDialogService.Confirm`. An informational toast goes
through `INotificationHub.Post`. The two services are orthogonal and may both
be injected.

## 6. `NotificationVM`

Render-side ViewModel that consumes a `Notification` and exposes UI-bindable
state with a timed auto-dismiss lifecycle.

```
NotificationVM:
    Notification    : Notification       # the consumed data object
    Lifespan        : TimeSpan           # default 60 s; injected at construction
    RemainingTime   : TimeSpan           # decays toward 0 via injected scheduler; within [0, Lifespan]
    Opacity         : double             # derived: RemainingTime / Lifespan; clamped [0.0, 1.0]
    IsResolved      : bool               # true once the hub notification is resolved
    DismissCommand  : ICommand           # resolves hub with Approve; cancels timer
    PropertyChanged : observable<string> # changed property names; completes at Dispose (C#: event)
    TickInterval    : TimeSpan           # optional, at construction; default none (no ticks)
```

Auto-dismiss: when `RemainingTime` reaches zero, the VM resolves the hub
notification with `NotificationReaction.Approve`. Manual `DismissCommand`
invocation cancels the lifespan timer so the auto-fire path cannot
double-resolve.

A `NotificationVM` built with the no-expiry factory arms no lifespan timer and no
decay tick, and never auto-dismisses. The factory takes the notification, the
hub and the scheduler. Its `Lifespan` is the 60 s default, its `RemainingTime`
equals `Lifespan`, and its `Opacity` is 1.0 at every read, before and after
resolution or disposal. Its `DismissCommand` resolves the notification with
`Approve`, and an observed hub resolution or disposal leaves both values
unchanged. The factory is `NotificationVM.WithoutExpiry` in C#,
`NotificationVM.without_expiry` in Python, `NotificationVM.withoutExpiry` in
TypeScript and Swift, and `NotificationVm::without_expiry` in Rust (ADR-0320).

`RemainingTime` stays within `[0, Lifespan]`. A clock that reads before the
start instant counts as the start instant, so `RemainingTime` is then
`Lifespan` and `Opacity` is 1.0. Every flavor keeps `Opacity` within
`[0.0, 1.0]` (ADR-0262).

Scheduler is injected at construction. Production code passes the default
system scheduler; tests pass a `TestScheduler` / fake clock for deterministic
time advancement. Chapter 11 §6.1 lists the scheduler and the virtual-time test
scheduler of each flavor. The VM reads the elapsed time from the scheduler's
`now` and arms its lifespan timer on that scheduler. Rust takes the scheduler
in `with_scheduler(notification, hub, scheduler, lifespan_ms)`. Its
`with_hub(notification, hub, lifespan_ms)` and `new(notification)`
conveniences use `SystemScheduler`. A Rust test advances a
`VirtualTimeScheduler` (ADR-0219).

Swift takes any `NotificationScheduler`, a Combine `Scheduler` that also
converts the interval between two of its instants to seconds. VMx conforms
`VirtualTimeScheduler`, `DispatchQueue`, `RunLoop`, and `OperationQueue`. The
Swift VM keeps no lock and runs its timers on the injected scheduler, so the
caller passes a serial scheduler on the thread that uses the VM, such as
`DispatchQueue.main` (ADR-0225).

A VM released without `Dispose()` can still auto-dismiss in C#, Python and
TypeScript, because the scheduler holds its timer. In Swift and Rust the timer
holds the VM weakly. Releasing every reference cancels auto-dismiss, and the
notification stays pending. Dispose a VM that leaves the visible list.

Resolution and disposal stop the clock (ADR-0197). The VM stops it at the first
of these steps: its own resolution, an observed hub resolution, or its
disposal. Its own resolution includes `DismissCommand` and auto-dismiss. From
that step on, `RemainingTime` and `Opacity` keep the values that they had at
that step, and a later clock advance does not change them. After auto-dismiss
they are 0 and 0.0. A real timer can fire while the clock still reads a little
before expiry. The VM then stores 0 and 0.0 too, and does not read the clock.

A failure raised by a `Pending` subscriber or a `PropertyChanged` handler during
auto-dismiss, or during a decay tick, is a stream-fed failure (chapter 03 §3.6,
ADR-0257). It never reaches the scheduler. Each flavor contains it by its
stream-fed route: C# discards it, Python logs it with `logger.exception`,
TypeScript reports it through rxjs `config.onUnhandledError`, and Rust catches
it. Swift needs no containment at expiry, because its subscribers cannot throw.
Auto-dismiss and `DismissCommand` commit the resolved state, then raise the
`IsResolved` change, then `RemainingTime` and `Opacity`, even when `hub.resolve`
throws. A `DismissCommand` hub failure keeps the route that its flavor gives a
command call. The VM-level containment covers the default auto-dismiss, which is
the default body of the expiry hook (`OnExpire` in C#, `_on_expire` in Python,
`onExpire` in TypeScript). An override of that hook is not contained. A failure
that it raises reaches the scheduler, as it did before ADR-0257. A decay tick
reschedules while `RemainingTime` is positive, even after a handler failed.
`ResolveWith`, which the `ConfirmationVM` approve and reject commands call (§7),
keeps its order.

`PropertyChanged` carries the flavor name of each changed property: C#
`IsResolved`, `RemainingTime` and `Opacity`; Python `is_resolved`,
`remaining_time` and `opacity`; TypeScript `isResolved`, `remainingMs` and
`opacity`; Swift `isResolved`, `remaining` and `opacity`; Rust `is_resolved`,
`remaining_time_ms` and `opacity` (`property_changes()`). With a positive
`TickInterval`, each tick raises `RemainingTime`, then `Opacity`, while
`RemainingTime` is positive and the VM is neither resolved nor disposed. With no
tick interval, the VM raises no change before its resolution. The stream
completes at `Dispose` in every flavor but C#, whose event has no completion
(ADR-0316).

A `NotificationVM` built over a disposed hub constructs normally. Its pending
subscription completes at once, and the hub ignores its resolve call. A VM built
while its notification is pending, or before `Post`, follows the rules above. For
a VM built after the hub resolved its notification, `IsResolved` is not specified
(ADR-0009 §2.9).

### 6.1 Lifespan timeline

```mermaid
gantt
    title NotificationVM lifecycle (60 s default)
    dateFormat X
    axisFormat %Ss
    section Visible
    Linear decay 1.0 → 0.0  :a1, 0, 60
    section Resolved
    Auto-dismiss (Approve)   :milestone, 60, 1
```

### 6.2 Commands during disposal (spec v3.30, ADR-0196)

`Dispose()` first marks the VM disposed and then disposes the commands that
the VM owns. These are `DismissCommand` and, for a `ConfirmationVM` (§7),
`ApproveCommand` and `RejectCommand`. From the moment the VM is marked
disposed, each of these commands reports `CanExecute == false`. This holds
also inside a `CanExecuteChanged` notification that a command raises while
`Dispose()` disposes the commands, and also for a command that is not yet
disposed. `Execute` stays a no-op, and disposal does not resolve the
notification. The order in which a VM disposes its commands is not specified.

## 7. `ConfirmationVM`

Extends `NotificationVM` with explicit Approve/Reject actions and a longer
default lifespan suitable for prompts that require a user decision.

```
ConfirmationVM (extends NotificationVM):
    Lifespan        : TimeSpan         # default 300 s (overrides NotificationVM default)
    ApproveCommand  : ICommand         # resolves hub with NotificationReaction.Approve
    RejectCommand   : ICommand         # resolves hub with NotificationReaction.Reject
```

Auto-dismiss behavior: `ConfirmationVM` does **NOT** auto-resolve on lifespan
expiry. A timeout means "user did not decide"; the notification remains pending
until explicit action. Consumers may compose a different timeout policy
externally.

`DismissCommand` (inherited) still resolves with `Approve` and cancels the
timer if the consumer provides a dismiss affordance.

`ApproveCommand`, `RejectCommand` and `DismissCommand` stop the clock as §6
describes, and so do an observed hub resolution and disposal. A confirmation
that expires without a decision is not resolved; its `RemainingTime` stays 0.

### 7.1 Lifespan comparison

Both VM types use a countdown timer, but differ in what happens at expiry:

```mermaid
gantt
    title NotificationVM vs ConfirmationVM lifespan
    dateFormat X
    axisFormat %Ss
    section NotificationVM (60 s default)
    Opacity decay       :a1, 0, 60
    Auto-dismiss        :milestone, 60, 1
    section ConfirmationVM (300 s default)
    Awaiting decision   :b1, 0, 300
    Timer expires (no auto-resolve) :milestone, 300, 1
```

Key difference: `NotificationVM` auto-resolves (`Approve`) at timer expiry;
`ConfirmationVM` does not — it stays pending until the user takes an explicit
action (`ApproveCommand`, `RejectCommand`, or `DismissCommand`).

## 8. Patterns

### 8.1 Service-as-VM adapter (recipe)

Hub state — e.g., `INotificationHub.Pending` — can be projected into a list of
`NotificationVM` instances that the application owns. `NotificationVM` is not a
component VM, so it cannot be the child type of a `CompositeVM`. Keep the VMs
in an application-owned list or observable collection, and drive that list
from the hub's `Pending` stream.

Language-neutral sketch:

```
vms = new ObservableList<NotificationVM>()            # application-owned list

hub.Pending.Subscribe(pending =>
    # add a VM for each new pending notification
    for notif in pending where not vms.Any(vm => vm.Notification == notif):
        vms.Add(new NotificationVM(notif, hub, scheduler))
    # remove and dispose each VM whose notification is no longer pending
    for vm in vms.ToList() where vm.Notification not in pending:
        vms.Remove(vm)
        vm.Dispose())
```

The notification hub is not a message hub. Do not pass it to a builder's
`Services(IMessageHub, …)` call. Pass it to each `NotificationVM`, which
resolves its notification through it. A view binds to `vms`; a component VM
that owns the list can expose it as a property.

Rust exposes the stream as `pending_stream()` and the current list as
`pending()`; the other flavors expose `Pending` as an observable. Rust builds
each `NotificationVm` with the constructors that §6 names.

Rust `NotificationVm` and `ConfirmationVm` have `dispose()`, as in the other
flavors (ADR-0178). Call it when the entry leaves the list. Dropping the entry
does not make a kept command inert: a kept command still resolves the hub until
its VM is disposed.

Rules for an application-owned list:

1. Keep one entry per pending notification, keyed by the notification's
   identity (reference identity where the flavor has it).
1. When an add makes the list longer than the application's cap, remove the
   oldest entry, resolve its notification in the hub, and dispose the entry. A
   notification that is hidden but still pending is rebuilt by the next
   delivery.
1. Remember each evicted notification until it leaves `Pending`, and
   never rebuild an entry for it.
1. Resolve evicted notifications after the list and the remembered set are
   updated. A resolve publishes `Pending` again, and the delivery re-enters the
   list update.
1. When a notification leaves `Pending`, remove its entry and call `Dispose()`
   on it exactly once. Dropping the entry is not enough (§8.1 above, ADR-0178).
1. If `Pending` can deliver on more than one thread, serialize the list update
   with one lock, and ignore deliveries after the owner closes.
1. When the owner is disposed, end the `Pending` subscription first, then
   dispose every entry.

Each rule comes from a defect in a showcase copy; ADR-0422 records why VMx ships
no list type.

This pattern generalises to any service whose state is an observable collection
of items. It is a documented composition recipe, not a normative spec addition —
no new spec primitive is introduced.

## 9. Conformance

Chapter 12 §19 holds the `NOTIF` IDs, and §30 holds the `DISP` IDs. The table
maps each ID to the rules of this chapter, and chapter 12 states the behavior
of each ID.

| IDs                                                | Rules                                                            |
| -------------------------------------------------- | ---------------------------------------------------------------- |
| `NOTIF-001`..`NOTIF-003`                           | §2.1 `Post`, §2.2 `Resolve`, §2.3 `Pending`                      |
| `NOTIF-004`, `NOTIF-005`                           | §1 primitives                                                    |
| `NOTIF-006`..`NOTIF-008`                           | §2.2 `Resolve` semantics                                         |
| `NOTIF-009`                                        | §3 `NullNotificationHub`                                         |
| `NOTIF-010`                                        | §4 bridging command decorators                                   |
| `NOTIF-011`, `NOTIF-012`, `NOTIF-014`..`NOTIF-016` | §6 `NotificationVM`, §6.1 lifespan timeline (ADR-0031)           |
| `NOTIF-013`                                        | §7 `ConfirmationVM` (ADR-0031)                                   |
| `NOTIF-017`                                        | §2.4 hub disposal (ADR-0037, ADR-0197)                           |
| `NOTIF-018`                                        | §6.2 commands during disposal (ADR-0196)                         |
| `NOTIF-019`                                        | §6 render state after resolution or disposal (ADR-0197)          |
| `NOTIF-020`                                        | §2.3 a `Pending` subscription after dispose (ADR-0197)           |
| `NOTIF-021`                                        | §6 timer and decay-tick failures (ADR-0257)                      |
| `NOTIF-022`                                        | §2.3 a failing `Pending` subscriber drops no snapshot (ADR-0274) |
| `NOTIF-023`                                        | §2.3 `Post`/`Resolve`/`Dispose` call-fed (ADR-0278)              |
| `NOTIF-024`                                        | §2 cross-thread delivery wait (ADR-0280)                         |
| `NOTIF-025`                                        | §6 change stream and tick interval (ADR-0316)                    |
| `NOTIF-026`                                        | §6 no-expiry factory (ADR-0320)                                  |
| `NOTIF-027`                                        | §2.1 post from synchronous code (ADR-0406)                       |
| `NOTIF-028`                                        | §2.1 duplicate `Post` (ADR-0499)                                 |
| `DISP-003`                                         | §2.4 hub disposal                                                |
| `DISP-004`                                         | §6 and §7 repeated rendering-VM disposal                         |
