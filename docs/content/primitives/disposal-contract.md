# 6.8. Disposal Contract

VMx disposal is safe to call from independent teardown paths. If a public
VMx-owned type exposes `Dispose()` / `dispose()`, the first call claims its
terminal work and every later or re-entrant call is a no-op. Completion,
terminal notifications, cancellation, and owned-resource cleanup happen at
most once.

This rule removes the need for host-side “already disposed” flags. It does not
make all later API calls behave alike: each type keeps its documented
post-dispose behavior.

## 6.8.1. Modeled Assignment After Disposal

Modeled assignment has one portable terminal rule in all five flavors. An
assignment that starts after disposal returns immediately. It does not compare
the candidate for equality. It does not change the retained model or the
snapshot. It does no modeled-hint work, validation, or command-state
recomputation. It calls no consumer callbacks. It sends no local notifications
and no hub messages. The last accepted model and all derived state values stay
readable and unchanged.

This admission guard covers modeled components and `FormVM`. Modeled
composites do not expose a settable retained model—their model input
configures a child factory—so they need no separate guard.

An assignment admitted before disposal keeps its ordinary completion and
notification contract. Continue cancelling network requests, renderer work,
tasks, and other application operations when their resources are no longer
needed; the VM guard prevents late state admission but does not replace
resource cancellation.

## 6.8.2. The Seven Disposal Families

| Family                        | Representative surfaces                                                                               | Cross-cutting ID | Detailed coverage                                                                                                                                                                                                                                                               |
| ----------------------------- | ----------------------------------------------------------------------------------------------------- | ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| VM and owner cascades         | Component, composite, group, aggregate, hierarchy, forwarding                                         | `DISP-001`       | `AGG-007`, `AGG-008`, `AGG-010`, `COMP-045`, `COMP-049`, `COMP-050`, `COMP-068`, `CVM-009`, `CVM-016`, `HIER-030`, `HIER-038`, `HIER-041`, `HIER-045`, `KEYED-002`, `KEYED-004`, `LIFE-004`, `LIFE-005`, `LIFE-006`, `LIFE-012`, `LIFE-013`, `LIFE-018`, `LIFE-021`, `LIFE-022` |
| Commands                      | Relay, async relay, composite/decorator, modeled CRUD                                                 | `DISP-002`       | `CMD-013`, `CMD-016`, `CMD-025`, `CMD-028`, `CMDD-011`..`CMDD-013`, `CMDD-017`, `CMDD-019`                                                                                                                                                                                      |
| Hubs and services             | Message hub, notification hub                                                                         | `DISP-003`       | `HUB-004`, `HUB-012`, `HUB-018`, `NOTIF-017`, `NOTIF-020`, `SUBV-003`                                                                                                                                                                                                           |
| Interaction owners            | Form, modal, notification rendering VMs                                                               | `DISP-004`       | `DIA-011`, `FORM-014`, `FORM-028`, `FORM-034`, `FORM-038`, `FORM-042`, `FORM-048`, `NOTIF-017`, `NOTIF-018`, `NOTIF-019`                                                                                                                                                        |
| Reactive helpers              | Derived property, expansion/search state, discriminator, delayed task, `ChoiceState`, `TreeSelection` | `DISP-005`       | `CHOICE-005`, `DISC-010`, `DISC-011`, `DLY-004`, `DPROP-011`, `DPROP-019`, `DPROP-021`, `EXP-008`, `HIER-040`, `SRCH-006`                                                                                                                                                       |
| Collection/projection helpers | Batch handles, paging, filtered projections, disposable collections                                   | `DISP-006`       | `COMP-013`, `COMP-035`, `GRP-006`                                                                                                                                                                                                                                               |
| Async resource owners         | AsyncResourceVM loader, commands, and accepted value                                                  | `ARES-010..011`  | —                                                                                                                                                                                                                                                                               |

`AggregateChangeStream` disposal is covered by `AGCH-010`.

Only types that are documented as thread-safe support disposal that races other
calls. These types claim terminal work atomically. Single-threaded flavors and
helpers still support repeated and re-entrant disposal on their execution
model.

## 6.8.3. Ownership Rules

- Every VM exposes its injected message hub as a read-only baseline member. The
  hub is shared infrastructure: VM disposal never disposes it.
- Subclass-owned, disposal-lifetime resources can be registered through
  `Own` (C#), `_own` (Python), or `own` (TypeScript, Swift, Rust). Cleanup runs
  exactly once in LIFO order after the subclass disposal hook. One failing
  cleanup is swallowed without blocking the rest.
- Registration after disposal cleans the resource immediately once.
- Reconstruct and destruct do not release disposal-lifetime registrations.
  Per-construct resources remain explicit in `OnConstruct`/`OnDestruct`.
- Container VMs (composites, groups, aggregates) dispose their children
  depth-first before their own teardown (`LIFE-013`). With no hook running on
  another thread, the order is children, the container's `Disposed`
  publication, subclass hook, LIFO owned registrations, stream completion,
  then commands. A child reached through several teardown paths has one
  observable terminal transition.
- A foreign dispose is a `dispose()` call while a construct or destruct hook of
  the VM runs on another thread. The VM then publishes `Disposed` first and
  waits for that hook. After the hook returns, the VM disposes its children
  and members, before its subclass hook (`LIFE-015`, spec 02 §7, §7.1,
  ADR-0179).
- With no hook running on another thread, the VM disposes its children and
  members inline, before it publishes `Disposed`. A `construct()`,
  `destruct()`, or `reconstruct()` call that starts during that cascade fails
  with the error that the call raises on a `Disposed` VM. It publishes nothing
  and runs no hook, even when a child's or member's dispose hook makes the
  call. A transition that started before the cascade commits no status other
  than `Disposed`, and its call returns as a call that disposal superseded
  (`LIFE-021`, spec 02 §7.2, ADR-0175).
- A child view-model registered with the owned-resource helper is not a
  container child. It is disposed parent-first: the parent publishes
  `Disposed`, runs its subclass hook, and then disposes owned registrations,
  including that child, in LIFO order.
- A member view-model registered with the member-disposal helper (`OwnMember`
  in C#, `_own_member` in Python, `ownMember` in TypeScript and Swift,
  `own_member` in Rust) is disposed depth-first instead: members are disposed
  in registration order, after a container's own children. For a dispose that
  is not foreign, this happens before the parent publishes `Disposed`
  (`LIFE-018`, spec 02 §7.1).
- No hook runs before the dispose cascade (ADR-0417). Register a view-model
  that must dispose first as a member. A teardown that must run before the
  children and members belongs in a construct-scoped reaction (ADR-0237) once
  the flavor ships it. Until then, an override of the public `dispose()` must
  start with a repeat-dispose guard, as the C# notes showcase does. Do not
  override a TypeScript `GroupVM.dispose()`: it can defer, and the override
  then runs while the tree is alive.
- A terminal cascade does not stop at a failing child or subclass hook. The
  teardown of every sibling still runs. The base teardown of the parent also
  runs. Flavors that throw or return results report the first failure only
  after all mandatory cleanup completes.
- Disposal deferred by an ownership transfer runs after commit or rollback.
- A committed transfer delivers both local membership events before it
  propagates a disposal failure. The old container sends no hub message,
  because its disposal is requested.
- A composite or group sends no `CollectionChangedMessage` once its disposal is
  requested, also when the disposal is deferred. A local subscriber or
  current-changed callback that disposes the container therefore suppresses
  the hub message of the change it observes. The local event is still
  delivered (spec 01 §1.4, ADR-0190).
- A disposed `HierarchicalVM` refuses `AddChild`, `RemoveChild`,
  `ReparentChild`, `InvalidateChildren`, `InvalidateSubtree`, and
  `AttachMany`, also where the call would do nothing. A transfer out of a
  disposed parent refuses too. A refused call changes nothing and publishes
  nothing. Spec 18 §7.1 lists the refusal channel of each flavor (ADR-0190).
- If rollback also triggers failing disposal, an earlier attachment failure
  stays first.
- Disposal requested from a current-changed callback is likewise deferred until
  selection publication finishes. Selection holds no membership transaction,
  so the callback never blocks on one (ADR-0173).
- Disposal that races an admitted construct or destruct hook waits until the
  hook settles. Terminal resource and stream teardown follow.
- Opposing hooks that cross-dispose use cycle-aware deferral. Neither thread
  deadlocks, and no post-hook child work begins after the parent becomes
  terminal. The admitted hook's lifecycle call runs the deferred cleanup. When
  the hook succeeds, that call reports the cleanup's first failure (ADR-0200).
  A hook failure stays first. The cycle-broken `dispose()` returns normally.
  Swift disposal does not throw, so Swift reports nothing. TypeScript runs on
  one thread and cannot form the cycle.
- A forwarding VM delegates disposal to the wrapped VM; it does not introduce
  reference counting. Resources registered through a forwarding VM belong to
  the wrapped VM and are released with its other registrations (`FWD-005`).
- Command decorators and composites do not dispose caller-owned inner commands
  unless their type-specific contract explicitly says they own them.
- `ServicedObservableCollection` and `KeyedServicedObservableCollection` never
  own or dispose their items and do not implement VM child-collection lifecycle
  interfaces.
- `PagedComposition` and `TokenPagedComposition` never own or dispose their items. A token
  pager destructs only items that its own failed auto-construct operation constructed
  (ADR-0261). The caller owns every item that the fetch returns (`COL-077`, ADR-0273).
- Subscription and batch handles release only the registration or batch scope
  they represent.
- `AsyncResourceVM` cancels active acquisition and releases its last accepted
  value on disposal. A loader that completes late cannot publish or become
  current; its acquired value is cleaned exactly once. Python invalidates the
  resource synchronously and schedules native cancellation and late-result
  registration on the operation loop. A caller-owned loop must stay runnable
  until admitted work is cancelled and drained; see
  [Python asyncio dispatcher ownership](services-messages-dispatching.md#669-python-asyncio-dispatcher-ownership).

## 6.8.4. Portable Inventory

This table lists the public disposal surfaces of VMx view models, commands,
collections, services, and Rust subscription handles. Test-support recorders
are not listed. In every row, a second or re-entrant dispose is a no-op. The
table uses concept names;
[Flavor Exceptions](#685-flavor-exceptions) lists spellings and every
flavor-specific difference.

| Type                                                                           | Dispose behavior                                                                | Later calls                                                                               | Released                                                                                                                                                                                           | Readable state            |
| ------------------------------------------------------------------------------ | ------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------- |
| VM families: component, read-only, composite, group, aggregate 1–6             | One `Disposed` transition; VM-local streams complete                            | Lifecycle calls other than dispose fail; container changes can refuse                     | Children depth-first, then subclass hook, LIFO owned registrations, stream completion, commands                                                                                                    | Status                    |
| `HierarchicalVM`                                                               | One `Disposed` transition; VM-local streams complete                            | Lifecycle calls other than dispose fail; structural calls refuse; other changes are inert | No children, which stay live (see [Disposing A Subtree](viewmodel-families/hierarchical-family.md#6274-disposing-a-subtree)); subclass hook, LIFO owned registrations, stream completion, commands | Status                    |
| Forwarding component and composite VMs                                         | Delegates to the wrapped VM, which completes once                               | Wrapped VM contract                                                                       | Delegates to the wrapped VM                                                                                                                                                                        | Wrapped VM contract       |
| Message hub                                                                    | Message stream completes once                                                   | Sends are ignored                                                                         | Pending transaction queue and subject                                                                                                                                                              | —                         |
| Relay command, with and without parameter                                      | Terminal disabled state                                                         | `CanExecute` is false; execute is inert                                                   | Trigger subscriptions                                                                                                                                                                              | —                         |
| Async relay command                                                            | Owned error channel completes once; the active operation is cancelled           | Disabled; execute is inert                                                                | One active cancellation handle and trigger subscriptions                                                                                                                                           | —                         |
| Composite, decorator, confirmation-decorator, and modeled-CRUD commands        | Owned error channel completes where present                                     | `CanExecute` is false; no inner work starts                                               | Event subscriptions and owned relay commands only; caller-owned inner commands stay caller-owned                                                                                                   | —                         |
| `FormVM`                                                                       | Approval, error, and validation streams complete once                           | Approve and deny are inert                                                                | Approve and deny commands                                                                                                                                                                          | Model and snapshot        |
| Notification hub                                                               | Pending stream completes once with no final snapshot; waiters resolve `Pending` | Post resolves `Pending`; resolve is inert; a new `Pending` subscription only completes    | Pending queue and waiters                                                                                                                                                                          | —                         |
| `NotificationVM`, `ConfirmationVM`                                             | Property-change stream completes once                                           | —                                                                                         | Timers, pending subscription, commands                                                                                                                                                             | Last render state         |
| `ModalVM`                                                                      | Idempotent dismiss; completion resolves once                                    | —                                                                                         | Waiters                                                                                                                                                                                            | First result              |
| `DerivedProperty`                                                              | Value-change and values streams complete once                                   | No recompute emission                                                                     | Source subscriptions                                                                                                                                                                               | Last value                |
| `ExpandableState`                                                              | Expansion stream completes once                                                 | Mutations and commands are inert                                                          | Expansion subscribers; expand, collapse, and toggle commands that were read                                                                                                                        | Last expansion value      |
| `ChoiceState`                                                                  | Change stream completes once                                                    | Select and the select command are inert                                                   | Change subscribers; the select command if it was read                                                                                                                                              | Last current value        |
| `TreeSelection`                                                                | Change stream completes once, without a value                                   | `Current` is null; select and clear are inert                                             | Hub subscriptions on the watched path; never a node                                                                                                                                                | —                         |
| `SelectionSet<TKey>`                                                           | Change stream completes once, without a value                                   | The selection is emptied; add, remove, toggle and the other operations are inert          | No hub subscriptions; no source                                                                                                                                                                    | —                         |
| `SearchableState`                                                              | Search streams complete once                                                    | Setters and search are inert                                                              | Search and source subscriptions                                                                                                                                                                    | Search term reads empty   |
| `DelayedTask`                                                                  | Cancels the pending action once                                                 | Schedule and cancel are inert                                                             | The pending scheduler handle                                                                                                                                                                       | `IsPending` is false      |
| `FilteredCompositeVM`, `ScoredFilteredCompositeVM`                             | Projection and `Reset` streams complete once                                    | The projection stops changing                                                             | Source subscription                                                                                                                                                                                | Frozen visible projection |
| `PagedComposition`                                                             | Paging streams complete where exposed                                           | Paging calls are inert; page reads remain                                                 | Source subscription                                                                                                                                                                                | Page reads                |
| `TokenPagedComposition`                                                        | Command stream completes once                                                   | Late fetch results cannot mutate or publish                                               | Load-more and refresh commands; held items through `cleanupItem`, when set                                                                                                                         | Accumulated state         |
| Batch handles from list, composite, and group operations                       | At most one Reset at outer batch exit                                           | The handle has no other behavior                                                          | One batch depth claim                                                                                                                                                                              | —                         |
| `AggregateChangeStream`                                                        | Output subscriptions complete once                                              | New subscriptions complete at once; membership and item changes are ignored               | Structural subscription and selected item subscriptions; never source items                                                                                                                        | —                         |
| `DiscriminatorVM`                                                              | Active-change stream completes once                                             | Mutations are inert                                                                       | Stream subject                                                                                                                                                                                     | Reads                     |
| `AsyncResourceVM`                                                              | Active operation is invalidated; commands and state stream complete             | Late work cannot publish                                                                  | Cancellation handle; accepted or late value is cleaned once                                                                                                                                        | Terminal state            |
| `ObservableList`, `ObservableDictionary` (Python only)                         | Every VMx-owned collection subject completes once                               | Mutations emit nothing                                                                    | Collection subjects                                                                                                                                                                                | Stored contents           |
| Hub, property-change, approval, and aggregate-change subscriptions (Rust only) | Detaches; no completion callback runs                                           | The handle has no other behavior                                                          | One subscriber registration                                                                                                                                                                        | —                         |
| `MessageRecorder` (Rust only)                                                  | Recording stops; the hub detaches the recorder                                  | No later message is recorded                                                              | Hub registration                                                                                                                                                                                   | Recorded messages         |
| Value streams and their subscriptions (Rust only)                              | Subscribers complete once; subscriptions detach                                 | Later sends are inert                                                                     | Subscribers                                                                                                                                                                                        | Last value                |

In the VM families row, a container change is a composite or group membership
or selection change: add, insert, remove, remove by index, replace, clear,
move, or a selection. These changes can refuse after disposal; the flavor
exceptions below state the result in each flavor. The refusal of `add`,
`remove`, `clear` and `move` is normative as `COMP-057` (chapter 06 §4.4).
A disposed `KeyedCompositeVM` finds no child by its key, as `KEYED-004` (chapter 06 §10) states.
A refused `CompositeVMOf` projection disposes the candidates nobody owns, as `COMP-058` (chapter 06 §6) states.
That cleanup, like the cleanup of a failed aggregate population, skips a
view-model that another view-model registered as its member, and an aggregate
slot refuses such a member (`AGG-009`, chapter 08 §2).
Every other change is inert.

In the `AggregateChangeStream` row, a reconciliation that runs at the same
time as disposal can hold a selected-item subscription that it staged but did
not commit. That reconciliation releases the subscription when it sees the
disposal, and the aggregate ignores its values (ADR-0214).

A subscription made after disposal to any stream in this table that its owner
completes at disposal receives completion only: no value, no error, and no
raise (ADR-0310, `DISP-015`).

Rows marked "only" exist in the named flavor. Every other row applies to every
flavor unless the exceptions below say otherwise.

## 6.8.5. Flavor Exceptions

### 6.8.5.1. C\#

- `MessageHub`, `AsyncRelayCommand`, and `TokenPagedComposition` claim disposal
  under a gate. `NotificationHub` claims it under a lock.
- VM lifecycle calls other than dispose raise. Property changes are inert.
- Composite and group `Add`, `Insert`, `Remove`, `RemoveAt`, `Clear`, `Move`,
  and the indexer setter raise `ObjectDisposedException`. A composite selection
  raises `ObjectDisposedException`, a null clear included, unless it assigns the
  child that is already current, which changes nothing.
- `RelayCommand`, `RelayCommand<T>` and `AsyncRelayCommand` raise one final
  `CanExecuteChanged` once they are inert (ADR-0311).
- The message stream is `Messages`; the derived-property streams are
  `ValueChanged` and `Values`. Post-dispose `DerivedProperty<T>` writes follow the
  type-specific validator contract.
- `NotificationVM` and `ConfirmationVM` stop their property-change surface.
  Later resolution paths are inert.
- Filtered projections expose no projection stream; the projection stops
  changing. `PagedComposition<T>` has no completion surface. After disposal,
  `PageSize` and `CurrentPageIndex` writes and the four move calls change no
  state and raise no `PropertyChanged` event (ADR-0214).
- `AsyncResourceVM<T>` releases its cancellation token source and loader
  registration.
- `AggregateChangeStream<T>.Batch` throws `ObjectDisposedException` after
  disposal.
- Disposing a command rethrows the first `CanExecuteChanged` handler failure after the
  triggers are released. `NotificationHub` `Post`, `Resolve` and `Dispose` rethrow the
  first `Pending` subscriber failure after the hub state is committed (chapter 03 §3.6
  call-fed route, ADR-0278, `NOTIF-023`).

### 6.8.5.2. Python

- VM families claim disposal under the lifecycle lock. `MessageHub` and
  `NotificationHub` use their own locks. `AsyncResourceVM` uses its resource
  gate.
- The terminal status is `DISPOSED`; illegal lifecycle calls raise.
- Composite and group `add`, `insert`, `remove`, `remove_at`, `clear`, `move`,
  item assignment, and item deletion raise `RuntimeError`. A composite selection
  raises `RuntimeError`, a null clear included, unless it assigns the child that
  is already current, which changes nothing.
- Commands complete their owned subjects once. The async relay command cancels
  one in-flight task.
- `NotificationHub` futures resolve `PENDING`, and post resolves `PENDING`.
  `ModalVM` resolves its awaiting futures once.
- `PagedComposition` and `TokenPagedComposition` complete paging streams where
  exposed and release source subscriptions and paging commands. Reads remain;
  late token fetches cannot mutate. After disposal, `PagedComposition`
  `page_size` and `current_page_index` writes and the four move calls change no
  state and emit nothing (ADR-0214). After disposal, `refresh()` also changes
  nothing and publishes nothing (`COL-087`, ADR-0308).
- `restore` and `reset` on a disposed `TokenPagedComposition` change nothing and
  publish nothing. With `cleanup_item`, the pager releases the items given to
  `restore`, because it does not hold them (`COL-101`, ADR-0454).
- `ChangeSet` clears its marks and completes `Pending` on disposal; a later mark
  or take changes nothing (`COL-092`, ADR-0309).
- `SelectionSet` empties its keys and completes `Changed` on disposal; a later
  operation changes nothing, and `add`, `remove` and `toggle` return false
  (`COL-097`, ADR-0324).
- `ObservableList` and `ObservableDictionary` are disposable only in Python.
- `AsyncResourceVM` invalidates the active operation synchronously. Native
  cancellation and late-value cleanup run on the operation loop; see
  [Ownership Rules](#683-ownership-rules).
- `AggregateChangeStream.batch()` raises `RuntimeError` after disposal.
- Disposing a command rethrows the first `CanExecuteChanged` handler failure after the
  triggers are released. `NotificationHub` `post`, `resolve` and `dispose` rethrow the
  first `Pending` subscriber failure after the hub state is committed (chapter 03 §3.6
  call-fed route, ADR-0278, `NOTIF-023`).

`execute()` returns no awaitable. To wait for its run, await `when_idle()` on the async
relay command. It returns when the body has ended, `is_executing` is false and the
completion notification was sent, and it never raises a failure of the run:

<!-- checked-snippet: langs/python/tests/unit/commands/test_when_idle_recipe.py#when-idle -->

```python
# execute() started a run of query_command, and it can still be in flight.
# Shutdown: cancel, wait until the run has settled, then dispose.
query_command.cancel()
await query_command.when_idle()
query_command.dispose()
```

The body of the run must not await its own `when_idle()`, because the run settles only
after the body ends (spec 04 §10.7, ADR-0468).

### 6.8.5.3. TypeScript

- The terminal status is `Disposed`; illegal lifecycle calls throw.
- Composite and group `add`, `insert`, `remove`, `removeAt`, `setAt`, `clear`,
  and `move` throw `Error`. Every composite selection after `Disposed` throws
  `Error`, a null clear and the child that is already current included.
- Commands complete their owned subjects once. The async relay command aborts
  one `AbortController`.
- `NotificationHub` promises resolve `Pending`. `NotificationVM` and
  `ConfirmationVM` release scheduler handles. `ModalVM` resolves its promise
  once.
- `PagedComposition` and `TokenPagedComposition` follow the Python paging
  behavior above.
- `BatchUpdateHandle` also implements `[Symbol.dispose]`.
- `AsyncResourceVM<T>` releases an abort controller.
- `AggregateChangeStream.withBatch` throws `Error` after disposal.
- Lifecycle hooks run on one thread, so no hook runs on another thread during
  disposal. A `construct()`, `destruct()`, or `reconstruct()` of a container
  from a child's dispose hook, or of a leaf from a member's dispose hook,
  throws `StatusTransitionError` for `Disposed` and runs no hook,
  as in the other flavors ([Ownership Rules](#683-ownership-rules)).

### 6.8.5.4. Swift

- `ObservableList` and `ObservableDictionary` expose no VMx disposal member and
  are outside this inventory.
- Publishers finish rather than complete. The terminal status is `.disposed`;
  illegal lifecycle calls throw.
- After `Disposed`, a composite `current` assignment or `setCurrent(_:)` of a
  member or `nil` changes nothing and does not throw. A non-member is still
  refused: `setCurrent(_:)` throws `CompositeMembershipError`, and the
  `current` setter traps. Composite and group `addResult(_:)`,
  `insertResult(_:at:)`, and `replaceResult(at:with:)` return
  `.failure(.attachmentFailed)`. So `add(_:)` stops a debug build with
  `assertionFailure` and changes nothing in a release build, and
  `insert(_:at:)` and `replace(at:with:)` change nothing. `remove(_:)` returns
  `false`, and `removeAt(_:)` and `clear()` return without a change.
  `move(from:to:)` throws `ContainerOwnershipError.attachmentFailed`.
- VM families claim disposal under the lifecycle lock. `MessageHub` and
  `NotificationHub` use their own locks. `TokenPagedComposition` claims it on
  its state queue.
- `MessageHub` releases only its pending transaction queue.
- Commands release cancellables and one active task.
- `NotificationHub` continuations resume `.pending`, `post` returns `.pending`,
  and `postWithoutWaiting` enqueues nothing.
- The modal type is `BasicModalVM`; its continuations resume once.
- `PagedComposition` finishes its property-change publisher once and releases
  the source-composite cancellable. Reads remain available. `pageSize` and
  `currentPageIndex` writes, the four move calls and `setSource(_:)` change no
  state and emit nothing (ADR-0214).
- `TokenPagedComposition` finishes its collection, property, and command
  publishers once.
- `BatchUpdateHandle` uses `deinit` as a safety net.
- `AsyncResourceVM<T>` cancels its operation task.
- `AggregateChangeStream.withBatch` after disposal runs the body and emits no
  `Batch` event.

### 6.8.5.5. Rust

- `PagedComposition::dispose` drops the composite-source subscription and
  stops all publication (ADR-0208). Page reads remain. After disposal,
  `set_page_size`, `set_current_page_index`, `next_page`, `previous_page`,
  `move_to_first_page`, `move_to_previous_page`, `move_to_next_page`,
  `move_to_last_page`, `set_source`, `push` and `remove_at` change no state and
  emit nothing (ADR-0254).
- `ModeledCrudCommands::dispose` detaches the `current_changed` trigger and
  disposes the confirmation decorators, which completes their error streams. It
  also disposes the create, update and delete relays that it built, which makes
  them inert (ADR-0210).
- `NotificationVm` and `ConfirmationVm` have no property-change stream.
  `dispose()` disposes their stable dismiss, approve and reject commands, so a
  kept command clone no longer resolves the hub. It stops the lifespan clock
  and keeps `is_resolved()` at its value at disposal. Clones share the disposed
  state (ADR-0178).
- VM families, including modeled composite and forwarding, dispose through
  `VmNode::dispose`. It returns `Ok(())` on a repeated call with no new work.
- A VM sends one `Disposed` message. It releases children, LIFO owned
  registrations, and its property-change stream. Illegal lifecycle calls return
  `VmxError::InvalidLifecycleTransition` from `Disposed` (ADR-0203).
- Composite and group `add`, `insert`, `remove`, `remove_at`, `replace`,
  `move_item` and `clear` return `VmxError::Disposed` and make no change
  (ADR-0187). Composite `set_current` returns `VmxError::Disposed` for every
  value, `None` and the child that is already current included.
- `MessageHub` claims disposal under its state mutex. It removes subscribers and
  drops queued messages instead of completing a stream.
- `Subscription` and `PropertyChangedSubscription` are the hub subscription
  handles; `Drop` is a safety net. `ValueStream` and `ValueSubscription` are
  the value streams.
- `RelayCommand` and `RelayCommandOf` release command state.
- `AsyncRelayCommand`, `CompositeCommand`, `DecoratorCommand`, and
  `ConfirmationDecoratorCommand` claim disposal through an atomic disposed
  state.
- `CompositeCommand`, `DecoratorCommand`, and `ConfirmationDecoratorCommand`
  release their inner-hub subscriptions, send one message on their own change
  hub, and dispose it once. Clones share the disposed state.
- `ConfirmationDecoratorCommand` also disposes its error hub once and releases
  error subscribers. Confirmation and execution are inert.
- `DerivedProperty`, `ExpandableState`, `SearchableState`, and
  `DiscriminatorVm` dispose their hubs once instead of completing streams.
  `DiscriminatorVm` also disposes its key stream. `DerivedProperty` also
  completes the typed stream of `value_changes()` and `values()`, and its
  recompute is inert.
- `TreeSelection` disposes its `current_changed` value stream once. Clones
  share the disposed state.
- `ChoiceState` disposes its `current_changed` value stream once. Clones share
  the disposed state.
- `FilteredCompositeVm` covers predicate and scored projections. It captures
  the frozen projection once, releases its source subscription, and completes
  its `changed()` stream.
- `TokenPagedComposition` claims disposal through a shared disposed gate. Its
  owned commands enter a terminal disabled state. Late work cannot commit pager
  state.
- `NotificationHub` claims disposal atomically. Dispose sends no final
  snapshot on `pending_stream()` and no `pending` message on
  `pending_changed()`. A later `pending_stream()` subscription
  completes at once with no replay. Waiters read `Pending`; post returns a
  pending result; resolve cannot re-enqueue (ADR-0197).
- `FormVm` enters a terminal inert state. It releases its command gate and
  approval callbacks; new approval subscriptions are inactive. Disposal calls
  the completion callback of each `subscribe_approved_with_completion`
  subscription once, after `errors_changed` and `approve_errors` complete. A
  subscription made after disposal completes at once (ADR-0210).
- `ModalVm` sets its result once.
- `AggregateChangeSubscription` detaches one output subscription.
  `AggregateChangeStream::batch` panics after disposal.
- A `construct()`, `destruct()`, or `reconstruct()` of a VM during its inline
  cascade, before it publishes `Disposed`, returns
  `VmxError::InvalidLifecycleTransition` from `Disposed` and publishes nothing ([Ownership Rules](#683-ownership-rules)).

## 6.8.6. Practical Teardown Pattern

Register every real teardown path and call disposal unconditionally:

```text
page unload ─┐
route switch ├─> root.dispose()
test cleanup ┘
```

Do not add a second consumer-side disposed flag merely to serialize those
paths. Keep ownership explicit: dispose the root and any independently owned
services, but do not dispose caller-owned objects through non-owning wrappers.
For async work, check the status after each await instead ([Checking For Disposal After An Await](../architecture/lifecycle-messaging.md#544-checking-for-disposal-after-an-await)).

The owned-resource contract is covered by `DISP-007..013` and ADR-0090. Inert
modeled assignment is covered by `DISP-014` and ADR-0091.

### 6.8.6.1. Draining Async Work Before Dispose

`dispose()` requests cancellation and returns; it does not wait. A cancelled
run can still be in its cleanup when `dispose()` returns.

An owner that must wait for its work keeps each awaitable that it starts. At
shutdown it cancels the work, awaits those awaitables, then disposes. VMx has
no drain member for a view-model (ADR-0419).

<!-- checked-snippet: langs/python/tests/unit/commands/test_drain_before_dispose_recipe.py#drain-before-dispose -->

```python
# The owner keeps each awaitable that it starts.
run = asyncio.ensure_future(export_command.execute_async())
await asyncio.sleep(0)

# Shutdown: cancel, wait for the run to end, then dispose.
export_command.cancel()
await asyncio.gather(run, return_exceptions=True)
export_command.dispose()
```

A command that `execute()` started gives the owner no awaitable. `AsyncRelayCommand`
has a wait for that run: `WhenIdleAsync()` in C#, `when_idle()` in Python and Rust, and
`whenIdle()` in TypeScript and Swift. [The Python section](#6852-python) shows it in the
same shutdown order.

A disposed `AsyncResourceVM` ignores a late loader result (spec 23 §10), so a
loader releases its own application resources in `finally`.
