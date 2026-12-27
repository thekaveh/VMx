# 06 — CompositeVM

`CompositeVM<VM>` is a container with selection: it holds an ordered list of child
viewmodels and exposes a `Current` slot that designates at most one child as the
selected one.

## 1. Variants

| Variant                            | Children source                                      | `Current` |
| ---------------------------------- | ---------------------------------------------------- | --------- |
| `CompositeVM<VM>` (non-modeled)    | builder factory `() -> Iterable<VM>`                 | yes       |
| `CompositeVM<M, VM>` (modeled)     | model factory `() -> Iterable<M>` + mapper `M -> VM` | yes       |
| `KeyedCompositeVM<TKey, VM>` (§10) | `Open(key, create)`, one child per key               | yes       |

The non-modeled builder factory is evaluated once, on the first `construct()`,
as for `GroupVM` (chapter 07 §3). A built composite has no children before
then (ADR-0204).

For domains that are natively recursive (trees), use `HierarchicalVM<TModel, TVM>` (chapter 18) instead of
recursively nesting `CompositeVM<M, VM>`. `HierarchicalVM` provides built-in parent / depth / path semantics
plus depth-first construction order.

## 2. Members

```
CompositeVM<VM> : ISelectableVmCollection<VM>:
    # IComponentVM members (see 01-concepts.md and 05-component-vm.md):
    Name, Hint, Type=Composite, IsCurrent, IsConstructed, Status,
    SelectCommand, DeselectCommand, SelectNextCommand, SelectPreviousCommand,
    ReconstructCommand, can_construct/construct/..., can_select/select/...

    # CompositeVM-specific:
    Current : VM?                        # may be null; one child or none

    # IList<VM>:
    Add(vm: VM) : void
    Remove(vm: VM) : bool
    Insert(index: int, vm: VM) : void
    RemoveAt(index: int) : void
    Replace(index: int, vm: VM) : void
    Clear() : void
    Move(fromIndex: int, toIndex: int) : void
    Count : int
    indexer [i] : VM
    iterator

    # Selection:
    select_component(vm: VM) : void
    deselect_component(vm: VM) : void
    can_select_component(vm: VM) : bool
```

### 2.1 The `ICompositeVM<VM>` contract

`ICompositeVM<VM>` is the compatibility name every `CompositeVM<VM>` realizes.
It extends the shared selectable VM collection capability,
`ISelectableVmCollection<VM>` (chapter 01 §1.4, ADR-0085), which adds `Current`
and the three `*_component` selection methods to the non-selecting collection
surface:

```
ICompositeVM<VM> : ISelectableVmCollection<VM>:
    Current : VM?                         # selection slot (§3)
    select_component(vm: VM) : void       # guarded selection (§3.1)
    deselect_component(vm: VM) : void
    can_select_component(vm: VM) : bool
```

The shared collection surface contributes `Add` / `Remove` / `Insert` /
`RemoveAt` / replacement / `Clear` / `Move` / `BatchUpdate` / `Count` / the
indexer / iteration / collection-change observation; `Current` and the three
`*_component` methods are the composite-specific additions over the base
`IComponentVM`. This is the interface `ForwardingCompositeVM<VM>`
(`09-forwarding.md`) wraps and delegates; chapter 09 references this declaration
as canonical rather than re-declaring it inline. `ICompositeVM<VM>` is the
language-neutral contract name; each flavor realizes it per the ADR-0006 idiom:
C# ships the literal `ICompositeVM<VM>` interface, Python the structural
`CompositeVMProto` (the `…Proto` convention catalogued in ADR-0009), and
TypeScript the structural `CompositeVMBase<VM>` shape the forwarding decorator
wraps. Swift realizes it as the `open class CompositeVM<Child>`, which
`ForwardingCompositeVM` subclasses and wraps. Rust has no separate interface: the
concrete `CompositeVm<T, D>` struct is the surface that `ForwardingCompositeVm`
holds and delegates to.

## 3. `Current` contract

- `Current` MAY be `null` (no child selected).
- If `Current` is non-null, it MUST be a member of the children collection.
- Setting `Current` to a value not in the children collection MUST raise. A
  child that an `Add`, `Insert`, index replacement or population has attached
  but not yet admitted is not in the collection for this rule (§4.3).
- Setting `Current = null` is always legal (no-op if already null), also while
  disposal of the composite is pending. The only refusal is a call inside the
  caller's own uncommitted membership transaction (§4.3).
- While disposal of the composite is requested or deferred, setting a non-null
  `Current` MUST raise. After `Disposed`, the composite keeps its documented
  post-dispose behavior (chapter 01 §4). When the value is also not a member,
  the disposal refusal applies, not the non-member refusal (§4.3, ADR-0217).
- Another thread's membership transaction never makes a selection fail or wait
  (§4.3, ADR-0173).
- A `Disposed` child is not selectable. Setting `Current` to it raises the
  non-member error (§4.3 rule 2, ADR-0189).
- When the child that is `Current` publishes `Disposed` from its own
  `dispose()`, the composite clears `Current` (§4.3 rule 9, ADR-0189).
- While the composite is `Destructing`, a non-null selection changes nothing
  and raises nothing (§4.3 rule 8, ADR-0188).
- A change to `Current` fires `PropertyChangedMessage("Current")` and updates the
  affected children's `IsCurrent` (raising their `PropertyChangedMessage("IsCurrent")`).
- If the builder enabled `AsyncSelection(true)`, the setter dispatches the work via
  `IDispatcher.Foreground` and returns immediately. The new `Current` is observable
  only after the dispatcher delivers. The call validates as the synchronous
  setter does, and the delivery validates again; a delivery that is no longer
  valid is a silent no-op (§4.3). If `AsyncSelection(false)` (the default), the
  setter is synchronous.

### 3.1 `select_component(vm)` / `deselect_component(vm)`

- `select_component(vm)` sets `Current = vm` after verifying `can_select_component(vm)`.
  If the predicate is false, the call raises. The one exception is a call
  that only §4.3 rule 8 refuses: it changes nothing and raises nothing.
- `deselect_component(vm)` sets `Current = null` after verifying `Current == vm`.
  If `Current != vm`, the call raises. This is a guarded convenience; the raw
  `Current = null` setter (§3) checks nothing else. Like every selection call,
  both calls are refused inside the caller's own uncommitted membership
  transaction (§4.3).
- `can_select_component(vm)` returns `true` iff `vm ∈ children` and `vm.Status == Constructed`,
  and `select_component(vm)` would not be refused now: `vm` is admitted, no
  disposal of the composite is pending, the composite is not `Destructing`,
  and the caller is not inside its own uncommitted membership transaction
  (§3, §4.3, ADR-0173, ADR-0188).
- The child `select()` and `deselect()` paths run the same checks. A refusal
  there changes nothing and raises nothing, in every flavor (chapter 05 §6,
  ADR-0188).

### 3.2 Initial `Current` selection and change callback (spec v2.6.0)

`CompositeVMBuilder<VM>` and `CompositeVMOfMBuilder<M, VM>` accept two
optional declarative hooks for `Current`. Without a selector, construct selects
nothing. When both hooks are present, each selector assignment that changes
`Current` calls the callback exactly once.

**`Current(selector)`** — `selector: Iterable<VM> -> VM | None`.

- **Timing.** The composite calls the selector during every construct phase,
  including the construct phase of `reconstruct()`. The call comes **after**
  all children have transitioned to `Constructed` and **before** the composite
  reaches `Constructed`.
- **Input.** The selector receives the composite's membership when it runs, so
  it sees a late child (§5.1).
- **Assignment.** The composite assigns `Current` to the return value through
  an internal **non-raising validated assignment**. It does NOT use the guarded
  `select_component` path, which raises on a non-child (§3.1, `COMP-009`).
  ADR-0050 corrects ADR-0042 §5.1, which called this assignment "the
  `SelectComponent` path".
- **Result.** A contained child gets the normal `Current` transition:
  `PropertyChangedMessage("Current")` plus the `IsCurrent` updates of §3. For
  `null` or a value that is not an admitted member, the assignment is a
  **silent no-op**. `Current` keeps its prior value (initially `null`), and no
  notification fires (ADR-0218, `COMP-053`).
- **Selection after reconstruct.** Destruct first sets `Current` to `null`
  (§5) and reports `null` to `OnCurrentChanged`, so each construct selects
  again. To restore the previous selection, record only the non-null values
  that `OnCurrentChanged` receives, and return the last one from the selector.
  If that child is no longer contained, the assignment is the no-op above
  (ADR-0158).

**`OnCurrentChanged(callback)`** — `callback: (VM | None) -> void`.

- The composite calls the callback synchronously after every `Current`
  transition, **after** the state is updated and the hub publishes
  `PropertyChangedMessage("Current")`. The callback receives the new `Current`
  value, which may be `null`.
- Re-entrant disposal from the callback is deferred through the
  current-publication lease. It completes after publication without
  deadlocking selection (§4.3).
- The shared cross-composite coordinator protects only validation and the
  committed state update. Hub publication and consumer callbacks run after the
  coordinator is released.

The construct walk's assignment uses committed membership and never waits
(ADR-0165, ADR-0173). Every flavor follows these rules:

- It opens no membership transaction. Another thread's open transaction
  neither fails it nor makes it wait. The composite reaches `Constructed` with
  the selected child current, also when that thread waits for the walk.
- A child that an `Add`, `Insert`, index replacement or population has
  attached but not yet admitted is not contained yet. Its rollback could still
  remove it.
- While disposal of the composite is requested or deferred, the assignment is a
  silent no-op. It is also a silent no-op on a thread that owns an uncommitted
  membership transaction of the composite (§4.3).
- A disposal requested from the assignment's own `OnCurrentChanged` or
  current-flag callbacks returns at once. The disposal starts after the
  publication and any open membership transaction end. The request does not
  wait for another thread's transaction.
- A transaction that detached the current child clears `Current` only while
  that child is still current. It never clears a selection made after the
  detach.
- The assignment is synchronous, also with `AsyncSelection(true)`: the
  composite reaches `Constructed` with the selected child already current.

The other selection paths commit in the same way (§4.3).

## 4. Collection change notification

The collection raises `INotifyCollectionChanged.CollectionChanged` events:

- `Add(vm)` → `CollectionChanged(action=Add, newItems=[vm], newIndex=Count-1)`.
- `Remove(vm)` → `CollectionChanged(action=Remove, oldItems=[vm], oldIndex=where vm was)`.
- `Insert(i, vm)` → `CollectionChanged(action=Add, newItems=[vm], newIndex=i)`.
- `RemoveAt(i)` → `CollectionChanged(action=Remove, oldItems=[old], oldIndex=i)`.
- `Replace(i, vm)` (index replacement) → `CollectionChanged(action=Remove, oldItems=[old], oldIndex=i)`,
  then `CollectionChanged(action=Add, newItems=[vm], newIndex=i)`, in every flavor (ADR-0496, `COMP-070`).
  A serviced collection's named replacement emits one `Replace` instead (chapter 21 §2.3.2).
- `Move(from, to)` → one `CollectionChanged(action=Move, oldItems=[vm], newItems=[vm], oldIndex=from, newIndex=to)`.
- `Clear()` → `CollectionChanged(action=Reset)` when it removes at least one child.
  `Clear()` on an empty composite raises nothing, publishes nothing and does not
  dirty a batch (ADR-0292).

Move follows chapter 01 §1.4 exactly: indices are validated before mutation,
same-index moves emit nothing, and a successful move preserves child identity,
parent, lifecycle, subscriptions, and `Current`.

After each local event, the composite publishes the equivalent
`CollectionChangedMessage` to its hub, sending it as itself (chapter 01 §1.4,
ADR-0142, `COMP-042`). Once its disposal is requested or deferred, it publishes
nothing, also for a change whose local event it has delivered (chapter 01 §1.4,
ADR-0190, `COMP-049`).

Rust `CompositeVm`, `GroupVm`, and `ModeledCompositeVm` expose the local
stream as `collection_changed()`, the name that `ServicedObservableCollection`
uses. It returns a `MessageStream` that receives each `CollectionChangedMessage`
before the container's hub. A hub batch never defers it (ADR-0208).

### 4.1 Batch updates (spec v1.1)

A composite MUST expose an idiomatic scoped batch API: a returned disposable /
context-manager handle, or a callback-taking method whose scope is the callback
invocation. While at least one batch scope is active, mutations (`Add`, `Insert`,
`Remove`, `RemoveAt`, `Clear`, index replacement) MUST NOT raise individual
`CollectionChanged` events. Move participates as one mutation. When the
outermost scope completes normally:

- If any mutations occurred during the batch, a single
  `CollectionChanged(action=Reset)` MUST be raised, followed by one hub
  `CollectionChangedMessage(action=Reset)`.
- If no mutations occurred, no event is raised and nothing is published.

Nested batches are ref-counted: only the outermost completion fires the `Reset`.
No hub message is published while a batch scope is active (`COMP-043`).

**Batch exit (ADR-0266).** The outermost completion raises the `Reset` and its hub
message while it holds the membership transaction, as §4.2 requires for publication.
It opens the transaction when none is open, and ends it after the publication. If a
membership transaction is already open when the batch completes, the `Reset` and its
hub message are deferred until that transaction ends. When the operation that ends the
transaction failed, its own failure is raised, and a failure of the deferred `Reset`
goes to the stream-fed route of chapter 03 §3.6 rule 4 (ADR-0408).

### 4.2 Atomic child ownership transfer (spec v3.21)

Child identity is exclusive. `Add`, `Insert`, index replacement, and builder
population MUST validate destination indices, same-container duplicate
identity, and self/ancestor cycles before changing either container.

When the child belongs to a different mutable composite or group, the
destination performs one transaction:

1. Capture the old parent, child index, selection/current flags, and deferred
   removal notification.
1. Remove the child from the old membership without destructing, disposing, or
   publishing.
1. Attach it to the destination and perform any required auto-construction.
1. Commit the old `Remove` notification before the new `Add` notification.
   Each container's hub message follows its own local event, so the hub also
   receives the old `Remove` before the new `Add` (`COMP-044`). An old parent
   whose disposal is requested sends no hub message (`COMP-049`).

The destination and any staged old parent remain under an exclusive membership
transaction through hooks and commit or rollback. Re-entrant structural
mutation of either protected container MUST fail before mutation; coherent
snapshot reads remain legal.

Child reservations use a deterministic acquisition
strategy so two reverse-order bulk populations cannot deadlock.

Selection
validation and assignment are one membership-gated operation that opens no
membership transaction, and deferred selection revalidates membership when it
executes (§4.3).

Concurrent flavors use a shared re-entrant coordination lane
for cross-composite validation and state commit, including the affected child
current flags, then release it before hub publication and consumer callbacks.
A structural mutator of a composite or group holds the membership transaction
through its publication (ADR-0264). See the publication paragraph below. Consumer code holds neither the shared lane nor a non-reentrant
membership mutex, so opposing callback graphs cannot retain one while acquiring
another container. A callback observes the selected child still constructed;
any deferred disposal cascade begins only after the callback returns.

A membership change never waits for another thread's membership transaction
(spec v3.30, ADR-0187). The membership changes are `Add`, `Insert`, index
replacement, population, the detach of a child that moves out of the
container, `Remove`, `RemoveAt`, `Clear` and `Move`.

While any thread holds the container's transaction, each of them MUST fail
before mutation, on the owner thread and on any other thread. Membership,
parent links, `Current` and the event stream stay unchanged. When the old
parent refuses a detach, the add that moves the child fails and rolls back
like any failed transfer. A refusal uses the "membership transaction in
progress" error of a re-entrant change:

- **Errors.** C# `InvalidOperationException`, Python `RuntimeError`,
  TypeScript `Error`, Swift `ContainerOwnershipError.attachmentFailed`, and
  Rust `VmxError::OwnershipTransactionInProgress`.
- **Swift calls that cannot throw.** Swift `remove(_:)` returns `false`.
  Swift `add(_:)` fails a debug assertion, and a release build returns with no
  change. Swift `insert(_:at:)`, `replace(at:with:)`, `removeAt(_:)` and
  `clear()` return with no change. A Swift caller that must see the refusal
  uses `addResult`, `insertResult` or `replaceResult`.
- **Rust `clear()`.** It returns `VmxResult<()>` and reports the refusal.

Only disposal waits for another thread's transaction, as the disposal
paragraph below says. Selection follows §4.3, and a wait for a child's
ownership gate follows chapter 03 §4.1 (`COMP-048`).

**Publication (ADR-0264).** A structural mutator of `CompositeVM` or `GroupVM`
holds the container's membership transaction from its first change until its last
publication step. Its local `CollectionChanged` subscribers and its hub message run
inside that interval. Every mutator in the membership list holds it, `Move`
included. A structural call on the same container made during that publication,
by a subscriber or from another thread, fails before it mutates anything, with the
error of a re-entrant change above. A subscriber that must change its own container
defers the change until the outer call returns. Calls on other containers and
selection (§4.3) are unaffected. A disposal requested during the publication starts
after the transaction ends.

If any step after preflight fails, both memberships, `Parent`, `Current`, child
current flags, lazy/builder population state, and the event stream MUST equal
their pre-call values. Bulk population rolls earlier transfers back in reverse
order if a later child fails. Lifecycle compensation is attempted. If a
consumer lifecycle hook makes compensation fail, that failure MUST be surfaced
and MUST NOT be swallowed; exact lifecycle restoration is then not claimed.
The reported failure MUST give access to the original operation failure and
to the first compensation failure (spec v3.30, ADR-0218):

- C# throws an `AggregateException`. `InnerExceptions[0]` is the original
  failure, and the compensation failures follow in order.
- Python raises the first compensation failure `from` the original failure.
- TypeScript throws `ContainerRollbackError`, with the original failure as
  `cause` and the compensation failure as `rollbackError`.
- Swift returns `ContainerOwnershipError.attachmentFailed` with a
  `ContainerRollbackError` payload, which has `originalError` and
  `compensationError`.
- Rust returns `VmxError::ContainerRollback { original, compensation }`.

In particular, when this attempt auto-constructed a previously destructed child
before admission failed, compensation destructs it back to its original state.
When that child's construct is still in flight at the rollback (a background
child), compensation does not wait. When the child's construct settles at
`Constructed` and the child has no parent, VMx calls the child's
`destruct()`. Neither the failed operation nor the container reports a
failure of that call. The failure goes where a failed fire-and-forget
background hook of that child goes (chapter 02 §2.5). In Rust that is the
child's `background_errors()` stream. A child that settles anywhere else, or
that has a parent by then, is left alone (ADR-0218, `COMP-054`). The rollback
clears the child's parent before it compensates the child.

Add, insert, replacement, and factory or bulk population MUST recheck
destination viability after successful construction hooks. Destination
disposal at that point rejects admission and performs the same exact rollback.
Replacement rollback identifies the candidate by identity. It restores the
displaced child before deferred disposal can take a terminal snapshot. It MUST
NOT mutate an unrelated member merely because the original index changed
(ADR-0118).

The selection rules of §4.3 keep `Current` out of the rollback: the owner
thread cannot select before the commit, and no thread can select a staged
child. A selection that another thread commits on an admitted child during the
step is independent of it and stays, as does the clear of the composite's own
`destruct()` (§5).

Disposal MUST observe a stable membership boundary. If the transaction-owning
thread requests disposal of a protected old parent from an attachment or
construction hook, that terminal request is deferred until commit or rollback;
a request from another thread waits for the same boundary. When that wait would
close a wait-for cycle, because the transaction owner already waits, directly or
through other threads, for the requesting thread, the request MUST NOT wait: it
is recorded as deferred terminal intent, and the owner disposes the container
when its transaction ends (ADR-0153, ADR-0166, ADR-0167). A
successful transfer commits removal before the old parent takes its disposal snapshot. A failed
transfer restores the child, parent metadata, selection, and lifecycle before
old-parent disposal snapshots and cascades through the restored child. Once the
request is pending, the protected container rejects any new structural admission
as disposal in progress. Destination disposal requested by its own hook still
causes attachment to fail and roll back (ADR-0122).

If deferred old-parent disposal fails after a successful transfer, both
committed local membership events still publish in old-remove/new-add order
before a throwing or result-based flavor propagates that disposal failure. Only
the new parent sends its hub message, because the old parent's disposal is
requested (chapter 01 §1.4). If
attachment has already failed, that earlier attachment failure remains the
reported first failure; deferred disposal still completes but cannot replace
it. Non-throwing flavors complete the same state and notification sequence
without adding an error surface. Lazy and bulk population that reached this
commit boundary stays materialized and MUST NOT reevaluate its factory because
the later disposal step failed.

Adding an identity already present in the destination or creating a parent
cycle fails without mutation. `Move` remains the only operation that reorders
an existing child within one container.

A forwarding component decorator is a valid child. The collection retains the
decorator instance supplied by the caller, while parent ownership, lifecycle,
current flags, and the built-in selection commands behave transparently through
the wrapped component (ADR-0123).

### 4.3 Selection during membership transactions (spec v3.30)

The selection calls are the `Current` setter, synchronous or asynchronous,
`select_component`, `deselect_component` and the child `Select` and `Deselect`
paths. The selection paths are the selection calls plus these commits:

- the delivery of an `AsyncSelection(true)` setter;
- the construct walk's assignment (§3.2);
- the destruct clear (§5);
- the clear that a detach commits, and the clear that a child's dispose
  commits (rule 9).

Every flavor follows these rules (ADR-0165, ADR-0173, ADR-0188, ADR-0189):

1. **No transaction.** No selection path opens, joins or waits for a membership
   transaction, on any thread. It validates and commits `Current` and the
   affected `IsCurrent` flags under the coordination lane and the membership
   gate, and publishes after it releases both. Another thread's open
   transaction neither fails nor delays it. Publications from two threads can
   interleave.
1. **Committed membership.** A child that an `Add`, `Insert`, index
   replacement or population has attached but not yet admitted is not a
   member for selection, on any thread. The setter raises the non-member
   error, and `can_select_component` returns `false`. The child becomes
   selectable when its add admits it, before `CollectionChanged` publishes.
   When the add moves the child from another parent, it admits the child
   after that parent's detach commit, so the old parent's detach clear never
   resets the `IsCurrent` flag of a selection in the new parent (`COMP-006`).
   A `Disposed` child is not a member for selection either. The setter
   raises the non-member error, the walk's assignment and an asynchronous
   delivery are silent no-ops, and `can_select_component` returns `false`.
1. **Disposal.** While disposal of the composite is requested or deferred, a
   non-null selection is refused. A null clear is never refused because of
   disposal. For a non-null selection, this rule applies before rule 2: a
   value that is not a member gets the disposal refusal (ADR-0217).
1. **The caller's own uncommitted transaction.** A membership transaction is
   uncommitted while its rollback could still undo a staged change: a child
   attached but not admitted, a staged population, or a child detached for a
   transfer whose commit has not run. On the thread that owns such a
   transaction of the composite, every selection call on that composite fails
   before it changes anything, also a null clear, with the "membership
   transaction in progress" error. The walk's assignment there is a silent
   no-op. From the commit on, including the transaction's `CollectionChanged`
   publication, the owner thread's selection commits under rule 1.
1. **Publication lease.** A selection path that changes `Current` holds the
   current-publication lease while it publishes `Current` and `IsCurrent` and
   runs `OnCurrentChanged`. Leases nest, so a selection from those callbacks
   commits under rule 1. A disposal requested on a thread that holds a lease
   returns at once and is deferred. A disposal requested on another thread
   first follows §4.2 for a foreign membership transaction; if a lease is still
   active after that, the disposal is deferred. A deferred disposal starts when
   the last lease ends and no membership transaction is open. The deferral
   stays set until the disposal starts, so no transaction and no non-null
   selection is admitted in between. The composite sends no collection hub
   message in between either (chapter 01 §1.4).
1. **Detach clear.** A transaction that detached the current child clears
   `Current` only while that child is still current.
1. **Asynchronous selection.** With `AsyncSelection(true)`, the setter
   validates at call time under rules 2, 3 and 4 and raises as the synchronous
   setter does. It then schedules the change and returns. The delivery commits
   under rules 1 and 5 and validates membership and rules 2, 3 and 4 again; a
   delivery that is no longer valid is a silent no-op. The walk's assignment
   and the destruct clear stay synchronous.
1. **Destructing.** While the composite is `Destructing`, a non-null selection
   that rules 2, 3 and 4 admit changes nothing and raises nothing, on every
   path. This covers the setter, `select_component`, the child `select` path,
   and the asynchronous call and its delivery. `can_select_component` returns
   `false`. A null clear commits as usual. The rule also applies in the
   destruct phase of `reconstruct()`.
1. **Dispose clear.** When a child publishes `Disposed` from its own
   `dispose()` while it is `Current`, the composite clears `Current` before
   that `dispose()` returns. The clear runs after the child publishes
   `Disposed`, in both disposal orders of chapter 02 §7. Like the detach clear,
   it clears `Current` only while that child is still current, and it commits
   under rules 1 and 5. It is not a selection call, so rules 3, 4 and 8 never
   refuse it. It publishes `PropertyChangedMessage("Current")` once and runs
   `OnCurrentChanged(null)` once. The child's `IsCurrent` becomes `false`, and
   the child publishes no message for it (chapter 02 §3 invariant 3). The
   composite's own dispose cascade does not clear `Current`. The clear does
   not run while disposal of the composite is requested or deferred, or after
   `Disposed`.

Each surface reports a refusal through the channel it already uses for that
case. The Swift `current` property setter cannot throw, so it traps
(ADR-0009); `setCurrent(_:)` is its catchable form. Two refusals are silent in
every flavor: a refused child `select()` or `deselect()` (chapter 05 §6), and a
selection that only rule 8 refuses (ADR-0188).

### 4.4 Membership changes after disposal (spec v3.30)

After `Disposed`, a composite or group refuses `add`, `remove`, `clear` and
`move` (ADR-0285). A refused call changes no member, order, parent link or
`Current`, and publishes no message. Each flavor reports the refusal on this
channel:

| Flavor     | add                                                      | remove                       | clear                            | move                                                               |
| ---------- | -------------------------------------------------------- | ---------------------------- | -------------------------------- | ------------------------------------------------------------------ |
| C#         | throws `ObjectDisposedException`                         | throws the same              | throws the same                  | throws the same                                                    |
| Python     | raises `RuntimeError`                                    | raises the same              | raises the same                  | raises the same                                                    |
| TypeScript | throws `Error`                                           | throws the same              | throws the same                  | throws the same                                                    |
| Swift      | `addResult(_:)` returns `.failure(.attachmentFailed(_))` | `remove(_:)` returns `false` | `clear()` returns with no change | `move(from:to:)` throws `ContainerOwnershipError.attachmentFailed` |
| Rust       | returns `Err(VmxError::Disposed)`                        | returns the same             | returns the same                 | returns the same                                                   |

`insert`, remove by index, replacement and selection after disposal follow
`docs/content/primitives/disposal-contract.md` §6.8.5 and are not part of
`COMP-057`.

### 4.5 Keyed reconcile (spec v3.30, ADR-0451)

A keyed reconcile makes the children of a composite or a group equal a snapshot
of items, matched by key. It adds the children of new keys, updates the known
ones in place, moves children into snapshot order and removes the others, in one
batch. It is a helper over the shared collection capability (chapter 01 §1.4). It
is no member of that capability or of `ICompositeVM<VM>`:

```
reconcile(collection: VmCollection<VM>, items: Iterable<I>,
    itemKey: I -> K,
    childKey: VM -> K,
    create: I -> VM,
    update: (VM, I) -> void = none)
```

| Flavor     | Form                                                                     |
| ---------- | ------------------------------------------------------------------------ |
| C#         | `collection.Reconcile(items, itemKey, childKey, create, update)`         |
| Python     | `reconcile(collection, items, item_key=, child_key=, create=, update=)`  |
| TypeScript | `reconcile(collection, items, { itemKey, childKey, create, update })`    |
| Swift      | `try collection.reconcile(items, itemKey:, childKey:, create:, update:)` |
| Rust       | `collection.reconcile(&items, item_key, child_key, create, update)?`     |

Rust has the method on `CompositeVm`, `GroupVm`, `ModeledCompositeVm` and
`ForwardingCompositeVm`, and its `update` is required. The key functions, `create`
and `update` are the callbacks of these rules:

1. **Preflight.** A disposed collection raises the disposed error. The helper then
   reads `items` once, and once the key of each item and of each current child, in
   order (ADR-0097). A key that two items or two children have raises the
   duplicate-key error. A failure of `items` or of a key function propagates.
   Until here nothing has changed, and neither `create` nor `update` has run. The
   helper reads no key again, so a key that `update` changes counts in the next
   reconcile.
1. **One at a time.** While a reconcile of a collection runs, another one of the
   same collection raises the re-entrant error before it reads a key. This covers
   a call from a callback, from a subscriber of the `Reset`, from another thread
   and through a forwarding decorator of the collection.
1. **Batch.** Rules 4 to 6 run inside one batch scope (§4.1).
1. **Remove.** Each child whose key no item has is removed, in child order. The
   removal of `Current` clears `Current` as usual (§3).
1. **Place.** For each item in order, a child with the item's key moves to the
   item's index when it is elsewhere, and `update` then receives the child and
   the item. An item whose key no child has goes to `create`, and the result is
   inserted at the item's index. That insert is an ordinary one, with ownership
   transfer (§4.2) and `AutoConstructOnAdd` (§5.1). A `Disposed` child is still a
   member, so it keeps its key.
1. **Checks.** The callbacks see the children as they are at that moment. After
   each callback and each change, the helper checks that the collection still
   holds what the helper left there, and at the end that the children are those of
   the items, in order. When something else changed them, it raises the
   changed-collection error. When a callback disposed the collection, it raises the
   disposed error. Rule 8 then applies.
1. **Publication.** The batch closes normally (§4.1). The collection publishes one
   local `Reset` and one hub `Reset` when its members or their order changed, and
   nothing otherwise. A call of `update` alone publishes nothing from the
   collection. The `Current` messages of rule 4 are not part of the batch, so they
   come before the `Reset`.
1. **Failure.** When a callback or a change of the collection fails, the helper
   stops there and keeps the changes that it made. It closes the batch, applies
   rule 9, and then raises that failure. A child that `create` returned and the
   collection refused stays the caller's, and the helper does not dispose it.
1. **Removed children.** After the batch has closed, each child that rule 4
   removed is destructed when it is `Constructed`, and then disposed, in the order
   of removal. A failure of one step stops no other step. The helper does not wait
   for the destruct hook of a background child, so the disposal can supersede a
   hook that has not started (chapter 02 §2.4). A child that has an owner
   again is skipped: `create` returned it, or a callback gave it a parent or
   registered it as a member.
1. **Result.** After a success, the children are those of the items, in order,
   each kept child is the same instance, and `Current` is unchanged unless rule 4
   removed it.

The call raises the first failure only, in this order: a failure of rules 4 to 6,
of the `Reset` publication in a flavor that raises it (chapter 03 §3.6), and of
rule 9.

A `Reset` can be later than rule 9. When the caller has a batch open on the
collection, or a membership transaction of another thread is open, the `Reset`
follows the end of that scope (§4.1), but the removed children are disposed
before the call returns.

A reconcile that a subscriber of the collection's own change starts fails at its
first change of the members, because the membership transaction is still open
(§4.2). By then, `update` and `create` can have run.

The errors are:

| Case               | C#                          | Python         | TypeScript | Swift `VMCollectionReconcileError` | Rust `VmxError`                  |
| ------------------ | --------------------------- | -------------- | ---------- | ---------------------------------- | -------------------------------- |
| Duplicate key      | `ArgumentException`         | `ValueError`   | `Error`    | `.duplicateKey`                    | `InvalidArgument`                |
| Disposed           | `ObjectDisposedException`   | `RuntimeError` | `Error`    | `.disposed`                        | `Disposed`                       |
| Re-entrant         | `InvalidOperationException` | `RuntimeError` | `Error`    | `.reconcileInProgress`             | `OwnershipTransactionInProgress` |
| Changed collection | `InvalidOperationException` | `RuntimeError` | `Error`    | `.membershipChanged`               | `OwnershipTransactionInProgress` |

The refusal of an insert, a removal or a move keeps the error of that call. In
Swift, a composite and a group report it as `ContainerOwnershipError`. For another
`VMCollection`, whose changes cannot report a refusal, the checks of rule 6 find
it as `.membershipChanged`.

The work of the helper is linear in the number of items and children, beside the
cost of the collection's own inserts, removals and moves. The number of moves is
not minimal (`COMP-067`..`COMP-069`).

## 5. Children construction orchestration

The non-modeled `CompositeVM<VM>` may be built with the fluent builder or the
additive positional-options form (`Create`/`create` — see `10-builders.md §7`);
both validate the same required fields (`name`, services, `children`) and produce
an identical VM.

`CompositeVM` overrides the base `construct()` and `destruct()` to coordinate
children:

- `construct()` proceeds through `Destructed → Constructing`. It calls
  `construct()` on every child. Without `Background(true)`, a child's
  `construct()` completes before it returns. With `Background(true)`, it
  returns at once, and the composite waits on status for the child to settle
  (chapter 02 §6, chapter 11 §4). Once every child is `Constructed`, the
  composite transitions to `Constructed` and emits its own status message.
- `destruct()` proceeds through `Constructed → Destructing`. If `Current != null`,
  the composite first sets `Current = null`. It then calls `destruct()` on every
  child; each call returns once that child reaches `Destructed`. Once every
  child is `Destructed`, the composite transitions to `Destructed`.
- Both walks skip a child that is `Disposed` (chapter 02 §6, ADR-0189).
- The destruct clear, also in the destruct phase of `reconstruct()`, commits
  under §4.3 rules 1 and 5. It is not a selection call, so §4.3 rules 3 and 4
  never refuse it. It never raises, waits or is skipped: it also clears while
  another thread holds a membership transaction, inside the composite's own
  transaction and while disposal is deferred (`COMP-005`, ADR-0173). A disposal
  from `OnCurrentChanged(null)` is deferred through its lease. A rollback does
  not restore a `Current` that the destruct cleared. A consumer selection made
  while the composite is `Destructing` changes nothing and raises nothing
  (§4.3 rule 8, ADR-0188). This covers a selection from
  `OnCurrentChanged(null)`, from a child's destruct hook and from another
  thread. `COMP-005` therefore holds when `destruct()` returns (`COMP-051`).

The order in which children are visited is unspecified by default. Chapter 02
§6 says that the reference implementations drive aggregate slots sequentially
and that every flavor's composites and groups start factory-populated children
during population (ADR-0299).

Both composite builders, and the options form of the non-modeled composite,
accept an optional `DestructOrder(ChildOrder)` (spec v3.30, ADR-0161):

- `Insertion` is the default. The composite keeps the current behavior, and
  every reference implementation walks the children first child first.
- `Reverse` makes `destruct()`, including the destruct phase of
  `reconstruct()`, and the `dispose()` cascade walk the children in reverse
  child order, last child first. The composite still sets `Current = null`
  before it destructs a child. The walk waits for each background child before
  it starts the next one. For a dispose that is not foreign, every child is
  disposed before the composite publishes `Disposed` (`LIFE-013`). A foreign
  dispose publishes `Disposed` first (chapter 02 §7).

The option does not change `construct()`. The rollback of a failed
population or a failed `Add`, `Insert` or `Replace` keeps its own order, newest
attachment first. The order is fixed when the composite is built.

### 5.1 Add after Constructed

A child added via `Add` AFTER the composite has reached `Constructed` does NOT
automatically `construct()` by default — the host MUST invoke it.

A composite built with `AutoConstructOnAdd(true)` (added in spec v1.1) MUST
automatically call `construct()` on any child added via `Add` / `Insert` after
the composite reaches `Constructed`, completing the child's transition to
`Constructed` BEFORE the `CollectionChanged` event fires. Builds default to
`false` for backwards compatibility.

With `AutoConstructOnAdd(true)`, a child added while the composite is still
`Constructing` is also started, and the composite reaches `Constructed` only
after that child does (chapter 02 §6). If its construction fails during the
add, the add fails and is undone. A child added before the construct walk
takes its membership snapshot (for example by the construct hook) is walked
like any other member. A child added after the snapshot is a late child: the
walk joins it and never restarts it, and if it fails while it is still a
member, the composite rolls back.

A child added before the snapshot has two possible starters: the add and the
walk. Each starts the child only when no construct of the child is in flight,
and checks this together with its start call (spec v3.30, ADR-0218). When the
walk finds the construct in flight, it joins it. When the add finds it in
flight, it does not start it again and does not wait for it. So neither the
add nor the composite fails because the other side started the child.

An add marks its start attempt done only after it ends its membership
transaction: after its commit, its local event and its hub message, or after
its rollback. A walk that waits on the attempt resumes only then, so the
composite publishes `Constructed` outside that transaction. A resumed walk
continues on the composite's foreground dispatcher (chapter 02 §6).

The construct walk counts members only (spec v3.30, ADR-0186). A member is a
child in the composite's membership when the walk checks it. These rules hold
for snapshot children and late children, with and without
`AutoConstructOnAdd(true)`:

1. Before the walk starts or joins a child, it checks under the membership
   gate that the child is a member, and skips a child that is not. It checks
   a late child after that child's add finished its start attempt.
1. After a child settles, the walk checks again. When the child is no longer
   a member, its result does not change the composite: a failure does not
   roll the composite back, and the walk goes on to the next child. A removal
   does not stop the wait; the walk goes on when the removed child settles.
1. A removal does not cancel, destruct or dispose the child. A child that the
   walk started before the removal finishes its own transition and can reach
   `Constructed`.

So a snapshot child removed before the walk reaches it is not constructed. A
snapshot background child or a late child removed while the walk waits on it
does not roll the composite back, whatever its result. A late child removed
before the walk reaches it is skipped. A failed add undoes its own attach, so
its child is removed too: the add fails, and the composite does not roll
back. The composite reaches `Constructed` when every remaining member has
(`COMP-047`).

With `AutoConstructOnAdd(true)`, the walk ends with a commit step under the
membership gate. The step joins a late child that an add started after the
walk's last scan. With none left, it writes `Status = Constructed` and
reserves the `Constructed` publication in the same gated section (chapter 02
§2.4). The publication follows when the transition completes.

Until then,
`Status` reads `Constructed`, but the transition is still in flight:
`construct()`, `destruct()` and `reconstruct()` raise as for an in-flight
transition (`LIFE-008`), and the `can_*` predicates return `false`.

An add in
this window follows the add-after-`Constructed` rule above, and the walk does
not join its child. A background child added in the window can therefore
still be `Constructing` when the composite publishes `Constructed`.

A walk
that disposal stopped, or that its construct hook abandoned by raising after
it started the walk, commits nothing. The commit step checks this under the
same lock as the status write. TypeScript writes and publishes the status
with no consumer code in between, so it has no window.

## 6. Modeled variant `CompositeVM<M, VM>`

Identical to `CompositeVM<VM>` except the children come from a model factory:

- Builder accepts:
  - `ChildrenModels : () -> Iterable<M>`
  - `ChildModelToChildViewModel : (M) -> VM`
- On the first `construct()` that commits a population, the composite evaluates
  `ChildrenModels()`, maps each `M` to a `VM`, and orchestrates children
  construction as above. A later `construct()` or `reconstruct()` keeps the
  children and does not call `ChildrenModels()`. A population that fails attaches
  nothing, so the next `construct()` calls it again. A disposed composite never
  calls it (`COMP-071`, ADR-0505).
- When the projector throws, the composite disposes the children it already
  projected for that population and keeps no children. It applies the
  candidate-cleanup rule of chapter 08 §2 (ADR-0224): it skips a child that has
  a parent, that another view-model registered as its member, that another
  ownership transaction holds, or that is an owner on the composite's ancestor
  chain, and it disposes each canonical ownership identity once. The
  projector's failure propagates. Swift projectors
  return plain values and cannot fail. A Rust projector fails by panicking: the
  composite applies the same cleanup, and the panic then resumes (ADR-0288).
- When the attach step refuses the projected population before any child's
  construct starts, the composite applies the same candidate-cleanup rule and
  keeps no children. The refusals are a null child (C#, Python and
  TypeScript), a duplicate child identity, a refused membership transaction,
  a refused reservation or parent transfer, and a disposal request. The
  refusal propagates. A failure after a child's construct starts rolls the
  population back as §4.2 says and disposes nothing, so a later `construct()`
  projects again (ADR-0286).

The model values themselves are NOT exposed on the composite; the composite is a
container of VMs, not models. Each child VM is responsible for holding its own
model.

## 7. Modeled CRUD commands (spec v2.0)

A modeled composite (`CompositeVM<M, VM>`) MAY opt into a CRUD command set via
the `ModeledCrudCommands<M, VM>` helper (designed in ADR-0016):

```
ModeledCrudCommands<M, VM>:
    CreateNewCommand    : ICommand    # invokes the create-new action
    UpdateCurrentCommand: ICommand    # invokes update(current_vm) when current != null
    DeleteCurrentCommand: ICommand    # invokes delete(current_vm) when current != null
```

The helper takes:

- A `current` provider (a function returning the current VM or `null`).
- A `create_new` action (a parameterless callable).
- An `update_current` action (a callable taking the current VM).
- A `delete_current` action (a callable taking the current VM).
- Optional `confirm_update` / `confirm_delete` async delegates that gate
  execution via `ConfirmationDecoratorCommand` (see chapter 04 §8.3).
- An optional `current_changed` trigger (`Observable<Unit>`) — typically derived
  from the `PropertyChangedMessage("Current")` that the owning composite sends on
  the hub (chapter 04 §4.2) — that raises the
  Update/Delete `CanExecuteChanged` when the selection changes, so consumers
  re-read `CanExecute` (spec v3, ADR-0049).

Behavior:

- `CreateNewCommand.CanExecute` returns `true` whenever the helper exists.
- `UpdateCurrentCommand.CanExecute` returns `true` iff `current != null`.
- `DeleteCurrentCommand.CanExecute` returns `true` iff `current != null`.
- When a confirm delegate is supplied, the command is wrapped in a
  `ConfirmationDecoratorCommand` and `Execute` resolves the confirm gate
  before invoking the action. The helper reads `current()` immediately before it
  calls the delegate (the confirmed item). After the delegate resolves `true`, the
  action runs only when `current()` returns that same item. Otherwise the command
  completes without running the action and without an error (ADR-0283).
- The `CanExecute` predicate **values** above (`true` iff `current != null`) are
  verified by `COMP-021` / `COMP-023`. Their **reactivity** is separate: because
  the predicates read the mutable `current` provider, `CanExecuteChanged` cannot
  fire on its own (chapter 04 §4), so a bound button's enabled state would go
  stale on every selection change. When a `current_changed` trigger is supplied,
  the helper wires it as a `Triggers` source on the Update and Delete commands so
  `CanExecuteChanged` fires the moment the selection changes and consumers
  re-read `CanExecute` (chapter 04 §4.2, ADR-0049). Supplying the trigger is
  RECOMMENDED whenever the commands are bound to UI; omitting it leaves
  `CanExecute` correct on demand but non-reactive. Exposing the optional
  `current_changed` parameter is, per ADR-0049, a clarification first realized in
  C#. All five flavors accept the trigger: C# (`currentChanged`),
  Python (`current_changed`), TypeScript (the `currentChanged` option field),
  Swift (`currentChanged`), and Rust (`ModeledCrudCommands::with_options`, which
  also takes the confirm gates, and `ModeledCrudCommands::with_current_changed`).
  The trigger also reaches the Update and Delete commands that a confirm gate
  wraps, and `dispose()` releases the trigger subscriptions.

Rust takes the two gates as `Fn() -> AsyncValue<bool>` closures in
`ModeledCrudCommands::with_options`, with the `current_changed` trigger. Its
Update and Delete accessors return `Arc<dyn Command>`; a gated command is a
`ConfirmationDecoratorCommand` and is awaited through `Command::as_async`.
`update_confirmation()` and `delete_confirmation()` return the gated command
with its concrete type, for its error stream, and `dispose()` disposes every
command the helper built (ADR-0210).

The helper is opt-in; the base `CompositeVM<M, VM>` retains its current shape.

The actions are synchronous callables. An application that needs an awaited and confirmed Save or Delete
on each item gives the item its own `AsyncRelayCommand` (chapter 04 §10) instead of this helper, and asks
for confirmation inside the command's task (ADR-0361, ADR-0431). Each such command acts on its own item,
so the current-item check of ADR-0283 does not apply to it.

## 8. Search / filter (spec v2.0, source reactivity v3.19)

A composite (or group) MAY opt into search/filter via the `SearchableState`
helper, which implements `ISearchable` from chapter 14 (designed in ADR-0014):

```
SearchableState<TItem>(                       # constructor arguments
    Items : () -> Iterable<TItem>,            # supplier; read at each recompute
    Predicate : (TItem, string) -> bool,      # user-supplied
    Debounce?,                                # default 1 second
    Scheduler?,                               # chapter 11 §6
    SourceChanged? : Observable<void>)        # optional invalidation signal

members:
    SearchTerm : string                       # read/write; debounced
    Filtered : Observable<list<TItem>>        # filtered set, recomputed on a
                                              # debounced SearchTerm change,
                                              # SourceChanged, or search()
    can_search() : bool
    search() : void                           # force immediate recompute
```

C#, Python, TypeScript (one options object) and Swift take the arguments in their
constructor; no flavor ships a builder. Rust has four constructors: `new` takes a
`Vec` snapshot, `from_items` a supplier, and `new_with_changes` and
`from_items_with_changes` add a source-change `MessageHub`.

Behavior:

- Setting `SearchTerm` to a new value starts an internal debounce. The default
  debounce is **1 second**; consumers may override it through the constructor
  (Rust: `with_debounce`). No flavor exposes the debounced term as a public
  stream; consumers observe `Filtered`.
- Construction starts no debounce, whatever the debounce length. The initial
  empty term is not a new value. After construction, `Filtered` emits only
  for a term change after its debounce, a `search()` call, or a source signal
  (ADR-0198). A replay of the current value to a new subscriber is not a new
  emission.
- After the debounce, the helper recomputes `Filtered` by applying
  `Predicate(item, search_term)` to each item in `Items` and emitting the
  list of matches.
- `Predicate` is user-supplied; common defaults (case-insensitive substring
  match) are NOT mandated by the spec.
- `search()` forces an immediate recompute, bypassing the debounce.
- `can_search()` returns `true` when at least one item is present (helpers
  MAY relax this).
- When an optional `SourceChanged` signal is supplied, every signal immediately
  re-reads `Items`, applies the current `SearchTerm`, and emits one filtered
  snapshot. The signal payload is ignored.

The debounce runs on an injected scheduler (chapter 11 §6). Swift
`SearchableState` takes only a `DispatchQueue`, so a Swift test cannot drive
its debounce with `VirtualTimeScheduler` (ADR-0219).

Rust maps the pushed output to one `Custom("filtered")` message on the
`filtered_changed()` hub, and consumers pull the projection with `filtered()`.
Rust sets the debounce with `with_debounce(Duration)` and the scheduler with
`with_scheduler(scheduler)`; the defaults are 1 second and `SystemScheduler`.

A zero debounce sends the message before `set_search_term` returns, as the C#,
Python and TypeScript helpers skip the debounce for zero. A `search()` call
sends its message at once and does not cancel a pending term delivery
(ADR-0219).

### 8.1 Source-change timing and batching (spec v3.19)

The source-change signal is independent of the search-term debounce. A signal
uses the current term immediately and MUST NOT cancel, restart, or otherwise
consume a pending debounced term delivery. That pending delivery still occurs
after its original quiet window. Each source signal produces one recompute even
when the resulting sequence is value-equal to the preceding snapshot.

`SearchableState` adds no source-change debounce or batch scope. It is
transparent to the supplied signal: N signals produce N recomputes. A source
collection, hub, or `AggregateChangeStream` that coalesces a mutation batch into
one signal therefore produces one recompute. Consumers needing both membership
and current-member changes SHOULD map the `AggregateChangeStream` from chapter
21 §9 to this signal; `SearchableState` MUST NOT create a second member registry.

The item supplier remains authoritative and MAY return a different collection
instance. The next source signal or explicit `search()` reads that replacement.
The signal subscription itself is fixed for the helper's lifetime.

### 8.2 Setup, termination, and ownership (spec v3.19)

When `SourceChanged` is present, construction MUST install its subscription and
then reconcile from `Items` again before returning. This closes the ordinary
initial-snapshot/attach gap without exposing constructor-only intermediate
snapshots. The supplier and source retain their own threading requirements;
`SearchableState` does not make concurrent mutation of an unsafe source safe.
If that reconciliation fails, construction MUST release the subscription before
the failure reaches the caller (ADR-0232).

Source completion stops automatic source-triggered recomputation only. A source
error, in flavors whose signal type can fail, has the same isolated effect: it
is not forwarded to `Filtered`. Term changes and explicit `search()` remain
operational until helper disposal. Swift encodes the signal with
`Failure == Never`; Rust's message-hub signal likewise has no error channel.

**Failing predicate or subscriber (spec v3.30, ADR-0191).** A predicate or
item supplier that fails during a recompute stops that recompute. `Filtered`
keeps its last snapshot and emits nothing. The failure is stream-fed under
chapter 03 §3.6, even for a zero debounce or a `search()` call, so it never
reaches the caller. The recompute subscription stays attached, and the next
term change, source signal or `search()` recomputes as usual. A failing
`Filtered` subscriber also follows chapter 03 §3.6. A failure in the
constructor's first filter, or in its post-subscribe reconciliation, still
reaches the constructor's caller. After a post-subscribe failure, the helper
first releases its subscription to `SourceChanged` (ADR-0232). Swift
predicates cannot fail. Rust evaluates the predicate when the caller pulls
`filtered()` or calls `search()`, so a panic reaches that caller, and a later
pull with a valid term returns the filtered items.

The helper owns only the subscription it creates. It MUST NOT dispose the source
signal, item collection, supplied items, predicate, or an upstream aggregate.
Disposal cancels the owned subscription exactly once, completes the
helper-owned filtered output according to the existing flavor contract, and
makes later source signals inert. Omitting `SourceChanged` preserves the
supplier-only compatibility path: source mutation alone emits nothing and an
explicit `search()` refreshes the view.

Consumers wire `SearchableState` to a composite by passing a supplier of its
children, such as `() => composite`, as `Items`. The helper is opt-in; the base
`CompositeVM<VM>` retains its current shape unchanged.

## 9. Filtered composite views (spec v3.1)

`FilteredCompositeVM<VM>` provides a cursor-owning visible projection over a
source `CompositeVM<VM>`. It does not implement `IFilterable<TItem>` (chapter 14
§2.6).

```
FilteredCompositeVM<VM>:
    source            : CompositeVM<VM>
    predicate         : (VM) -> bool
    Visible           : IReadOnlyList<VM>
    VisibleCount      : int
    Current           : VM?
    Changed           : Observable/Event
    CollectionChanged : Observable/Event (Reset only)
    Wrap              : bool  # default false

    SetPredicate(predicate)
    Refresh()
    SetComparer(comparer?)
    SetCurrent(vm?)
    MoveToNextVisible()
    MoveToPreviousVisible()
    MoveToFirstVisible()
    MoveToLastVisible()
    Dispose()
```

`SetCurrent` raises for a non-null item that is not visible and changes
nothing. Swift `setCurrent(_:)` and the `current` setter cannot throw without
a source break, so they trap; `setCurrentResult(_:)` returns the refusal as a
failure (ADR-0217).

The source composite remains the owner of child membership and lifecycle. The
filtered view owns the visible projection and its own current slot in the visible
domain. When the source mutates or the predicate changes, the projection is
recomputed and current is reconciled according to a cursor policy:

- `SnapToFirst`: after each recompute, if current is null or filtered out,
  select the first visible item (null when nothing is visible). A null current
  set by `SetCurrent(null)` therefore lasts only until the next recompute.
- `Clear`: if current is filtered out, clear current. A null current stays null.
- `PreserveIfVisible`: a deprecated alias of `Clear` with the same behavior
  (ADR-0443). Every flavor keeps the member and marks it deprecated.

Under every policy, a current item that stays visible stays current. The policy
is a construction argument, `SnapToFirst` by default. It also sets the start
state: a `SnapToFirst` view starts on the first visible item, and a `Clear` view
starts with no current item.

`Changed` fires once after each projection recompute (a source mutation, a
predicate change, or a refresh), and once when `SetCurrent` or a visible move
changes `Current`. A handler reads the new `Visible` and `Current`. `Dispose()`
completes the stream where the flavor's stream completes, and later calls fire
nothing (ADR-0207).

`Refresh()` runs the current predicate again over the current source children
and reconciles `Current` by the cursor policy, exactly as a predicate change
does. It fires `Changed` once and publishes the collection `Reset` of that
recompute. On a disposed view it changes nothing and fires nothing. On a scored
view, `RefreshScores()` and `Refresh()` run the same recompute. In C#, Python and
TypeScript, a predicate that throws during `Refresh()` leaves `Visible`,
`Current` and `Changed` unchanged, and the error propagates (`COMP-061`,
ADR-0307).

A filtered view is also an observed paging source (chapter 21 §5.5). C#, Python
and TypeScript enumerate it as `Visible`. After each projection recompute, after
`Current` is reconciled and before `Changed`, it publishes one collection
`Reset`: C# `CollectionChanged`, Python `on_collection_changed`, TypeScript and
Swift `collectionChanged`, Rust `visible_changed()`. A change of `Current` alone
publishes none. A failing `Reset` subscriber follows the same rule as a failing
`Changed` subscriber. `Dispose()` completes this stream where `Changed`
completes (`COL-084`, ADR-0305).

`ScoredFilteredCompositeVM<VM>` filters out null/absent scores and orders visible
items by descending score with source-order stable tie breaks. `RefreshScores()`
forces a recompute when external score state changes.

A view can carry a comparer: C# `IComparer<VM>`, Python `key` with `reverse`, a
TypeScript compare function, Swift `areInIncreasingOrder`, or a Rust closure
that returns `Ordering`. The comparer orders the items that pass the predicate,
and equal items keep source order. A scored view orders by descending score,
then by the comparer, then by source order. Setting or clearing the comparer is
a projection recompute, and it changes nothing after `Dispose()`. In C#, Python,
TypeScript and Rust, a comparer that throws (Rust: panics) in the setter leaves the
previous comparer, `Visible` and `Current` in place, and the error propagates
(`COMP-059`, `COMP-060`, ADR-0306, ADR-0477). A Swift comparer cannot throw.

The moves `MoveToNextVisible()`, `MoveToPreviousVisible()`, `MoveToFirstVisible()`
and `MoveToLastVisible()` select a visible item through `SetCurrent`, and they
read only the view's own `Current`. A disposed view ignores all four. On an empty
projection each move sets `Current` to null. `MoveToFirstVisible()` selects the
item at index 0 of `Visible`, and `MoveToLastVisible()` selects the item at index
`VisibleCount - 1`; both use the order of `Visible`, so a comparer decides which
item is first (ADR-0306). Next and previous select the first visible item when
`Current` is null or not visible, with or without `Wrap`. Otherwise they step one
item. Without `Wrap`, next on the last item and previous on the first item leave
`Current` unchanged. With `Wrap` set to true, next on the last item selects the
first item, and previous on the first item selects the last. When the only visible
item is `Current`, every move leaves `Current` unchanged, with or without `Wrap`.
`Changed` fires once when a move changes `Current` and never when it does not. A
move that changes only `Current` publishes no collection `Reset`. Setting `Wrap`
stores the value, fires nothing, and moves nothing, also after `Dispose()`
(`COMP-062`..`COMP-065`, ADR-0333).

A view whose first recompute throws, from its predicate or its scorer, detaches
from its source before the failure propagates (ADR-0224). A later source change
runs neither the predicate nor the scorer of the unreachable view. A C#
`ScoredFilteredCompositeVM` with a null scorer detaches the same way. Swift and
Rust predicates and scorers return plain values and cannot fail.

## 10. Keyed composite (spec v3.30, ADR-0452)

`KeyedCompositeVM<TKey, VM>` is a composite that opens one child per key, for example one page per tab or one
inspector per selected kind:

```
KeyedCompositeVM<TKey, VM> : CompositeVM<VM>:
    KeyedCompositeVM(name, hub, dispatcher, retention: KeyedRetention = DisposeInactive)
    Open(key: TKey, create: TKey -> VM) : VM
    TryGet(key: TKey) : VM?
    ActiveKey : TKey?                     # the key of Current
    Close(key: TKey) : bool

KeyedRetention: DisposeInactive | RetainAll
```

| Flavor     | Open                            | Lookup             | Active key                          | Close            | `KeyedRetention`                 |
| ---------- | ------------------------------- | ------------------ | ----------------------------------- | ---------------- | -------------------------------- |
| C#         | `Open(key, create)`             | `TryGet(key)`      | `ActiveKey`, `TryGetActiveKey(out)` | `Close(key)`     | `DisposeInactive`, `RetainAll`   |
| Python     | `open(key, create)`             | `get(key)`         | `active_key`                        | `close(key)`     | `DISPOSE_INACTIVE`, `RETAIN_ALL` |
| TypeScript | `open(key, create)`             | `get(key)`         | `activeKey`                         | `close(key)`     | `DisposeInactive`, `RetainAll`   |
| Swift      | `try open(key, create:)`        | `get(key)`         | `activeKey`                         | `try close(key)` | `.disposeInactive`, `.retainAll` |
| Rust       | `open(key, \|key\| Ok(child))?` | `get_by_key(&key)` | `active_key()`                      | `close(&key)?`   | `DisposeInactive`, `RetainAll`   |

It has no children factory, and it always works as with `AutoConstructOnAdd(true)` (§5.1) and `AsyncSelection(false)`
(§3). The retention is fixed at construction. The keys are compared as in the flavor's hash map, and they need a stable
equality and hash (chapter 21 §2.9). A Rust `KeyedCompositeVm` wraps a `CompositeVm`, as the modeled composite does.
`as_composite()` returns it, and the keys follow every change that is made there. Its constructor takes the retention as
a required argument, because Rust has no default arguments.

1. **One call at a time.** While an `Open` or a `Close` of the container runs, another `Open` or `Close` of it raises
   the re-entrant error and changes nothing. This covers a call from `create`, from a hook, from a subscriber and from
   another thread.
1. **Existing key.** `Open` of a key that has a child makes that child current and returns it. It does not call
   `create`. A child that is `Disposed` is still a member, so it keeps its key. `Open` then raises the refusal of the
   setter (§4.3 rule 2), until `Close` ends the key.
   - The change of `Current` checks where it commits that the child still has its key. Another thread, or a callback, can
     take the child out after `Open` found it, and can add it again without a key (rule 7). The key has no child then, so
     `Open` selects nothing yet and goes on with rule 3.
1. **New key, construct first.** `Open` calls `create(key)` and adds the result as `Add` does (§4.2, §5.1), so a
   `Constructed` container constructs it. The child gets the key when the add admits it (§4.3 rule 2), so a subscriber
   of the add finds it by the key. Then `Open` makes it current.
   - When `create` fails, nothing changes. When the add fails, for example because the child's construct fails, the add
     rolls back. `Open` then disposes the new child by the candidate-cleanup rule of chapter 08 §2, which skips a child
     that belongs to someone else, and raises the failure. When the setter refuses the new child, for example because
     it is `Disposed`, that child leaves again as in rule 4, and `Open` raises the refusal. In each case the previous
     child stays current and keeps its key.
   - A callback of the add can make the new child current and then dispose it. The setter refuses the child then too, but
     the switch has happened. So the new child stays a member with its key, rule 4 applies, and `Open` raises the
     refusal.
   - `Open` does not wait for the construct of a background child. The child is current while it is `Constructing`, and
     a later failure does not bring the previous child back.
   - While the container is `Destructed`, the child is added without a construct and becomes current. While it is
     `Constructing`, the add constructs the child (§5.1). While it is `Destructing`, the selection changes nothing
     (§4.3 rule 8), so rule 4 does not apply, and the next construct selects the child of rule 8.
1. **Leave.** Under `DisposeInactive`, once rule 2 or 3 has made a child current, the previous child leaves. It is the
   active child that the container remembered when `Open` started (rule 8). So an `Open` after a destruct ends the child
   that was active before the destruct, and an unkeyed `Current` never leaves. The previous child stays when it is the
   opened child, or when a callback made it current again. A child that leaves is removed, loses its key, is destructed
   when it is `Constructed`, and is then disposed, as in §4.5 rule 9. A child whose removal the container refuses (§4.2)
   stays a member with its key. The removal checks where it commits that the child still has its key. A child that has
   lost it belongs to the caller (rule 7): it is not removed and not disposed. No other child is touched. A failure of a
   subscriber, of the removal, of the destruct or of the dispose stops no later step, and `Open` raises the first one
   when the switch is complete.
1. **`RetainAll`.** Nothing leaves. The previous child stays a member and keeps its key.
1. **`Close(key)`.** It returns false for a key without a child. Otherwise that child leaves as in rule 4, under either
   policy, and `Close` returns true. The removal clears `Current` when the child is current. When the child has lost its
   key before the removal commits, nothing leaves, and `Close` returns false.
1. **Other changes.** The other operations of a composite stay available. A child that `Add`, `Insert`, a replacement or
   a keyed reconcile adds has no key. This includes a child that a callback adds during an `Open`, also the opened child
   when the callback removed it first. A keyed child that `Remove`, `RemoveAt`, `Clear`, a replacement, a transfer to
   another container or a keyed reconcile takes out loses its key where that change commits. The container does not
   dispose it; only a reconcile does (§4.5 rule 9). A change that is rolled back keeps the key, and so does `Move`. A
   selection through the setter, `select_component` or the child's `Select` disposes nothing, so an inactive child can
   stay under both policies. `ActiveKey` is the key of `Current`, or null when `Current` is null or has no key.
1. **Reconstruct.** The container remembers the active key. Each change of `Current` replaces it, and a null or unkeyed
   `Current` forgets it, except the clear of a destruct (§5). At the time of §3.2, each construct makes the child of
   that key current, if it is still a member.
1. **Disposal.** Disposing the container follows §5. After `Disposed`, `TryGet` and `ActiveKey` are null, and `Close`
   returns false. `Open` still calls `create`. The add then refuses the child (§4.4), and rule 3 applies.
1. **Messages.** `Open` and `Close` publish what the add, the selection and the removal publish, in this order, and
   nothing more. `ActiveKey` changes only together with `Current`, so the `Current` message announces it too. When the
   caller has a batch open, the `Reset` follows the end of that batch (§4.1), after the previous child is disposed.

The re-entrant error is `InvalidOperationException` in C#, `RuntimeError` in Python, `Error` in TypeScript,
`KeyedCompositeError.operationInProgress` in Swift and `VmxError::OwnershipTransactionInProgress` in Rust. Every other
failure keeps the error of the step that failed.

Without an active key, C# `ActiveKey` returns the default value of `TKey`, which is a possible key when `TKey` is a value
type. `TryGetActiveKey` tells the two apart. In every flavor, a key type that has a null-like value has the same
ambiguity in `ActiveKey`.

## 11. Conformance

Chapter 12 §8 and §20 hold the `COMP` and `SRCH` IDs, §30 holds the `DISP` IDs,
and §35 holds the `KEYED` IDs. The table maps each ID to the rules of this
chapter, and chapter 12 states the behavior of each ID.

| IDs                                            | Rules                                                                                           |
| ---------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| `COMP-001`, `COMP-002`                         | §4 collection change notification                                                               |
| `COMP-003`, `COMP-008`, `COMP-009`, `COMP-011` | §3 `Current` contract, §3.1 `select_component` / `deselect_component`                           |
| `COMP-004`, `COMP-005`                         | §5 children construction orchestration                                                          |
| `COMP-006`, `COMP-010`                         | §3 `IsCurrent` changes and `AsyncSelection(true)`                                               |
| `COMP-007`, `COMP-071`                         | §6 modeled variant; §1 and §6 one population (ADR-0505)                                         |
| `COMP-012`, `COMP-047`                         | §5.1 add after `Constructed` and the construct walk (ADR-0186)                                  |
| `COMP-013`                                     | §4.1 batch updates                                                                              |
| `COMP-014`..`COMP-018`                         | §8 search / filter (ADR-0014)                                                                   |
| `COMP-019`..`COMP-024`                         | §7 modeled CRUD commands (ADR-0016)                                                             |
| `COMP-056`                                     | §7 modeled CRUD confirmed action (ADR-0283)                                                     |
| `COMP-025`, `COMP-026`, `COMP-053`             | §3.2 builder hooks (ADR-0042, ADR-0218)                                                         |
| `COMP-027`                                     | chapter 01 §1.3 and chapter 05 §6.1 `Parent` back-reference                                     |
| `COMP-028`..`COMP-037`                         | §9 filtered composite views                                                                     |
| `COL-084`, `COL-085`                           | §9 filtered view as a paging source (ADR-0305)                                                  |
| `COMP-038`..`COMP-041`, `COMP-048`, `COMP-054` | §4.2 atomic child ownership transfer (ADR-0187, ADR-0218)                                       |
| `COMP-042`..`COMP-045`                         | §4 hub publication (chapter 01 §1.4, ADR-0142)                                                  |
| `COMP-046`                                     | §5 `DestructOrder` (ADR-0161)                                                                   |
| `COMP-049`                                     | §4 disposal during publication (ADR-0190)                                                       |
| `COMP-050`..`COMP-052`                         | §3, §3.1, §4.3 and §5 `Disposed` child, `Destructing` and child `select()` (ADR-0188, ADR-0189) |
| `COMP-055`                                     | §4.1 batch exit, §4.2 publication                                                               |
| `COMP-057`                                     | §4.4 membership changes after disposal (ADR-0285)                                               |
| `COMP-058`                                     | §6 refused projection cleanup (ADR-0224, ADR-0286)                                              |
| `COMP-059`                                     | §9 comparer order with stable ties (ADR-0306)                                                   |
| `COMP-060`                                     | §9 scored order: descending score, then the comparer, then source order (ADR-0306)              |
| `COMP-061`                                     | §9 `Refresh()` recompute without a source change (ADR-0307)                                     |
| `COMP-062`..`COMP-065`                         | §9 first, last and wrap moves (ADR-0333)                                                        |
| `COMP-066`                                     | §4.1 batch exit after a failed operation (ADR-0408)                                             |
| `COMP-067`..`COMP-069`                         | §4.5 keyed reconcile (ADR-0451)                                                                 |
| `COMP-070`                                     | §4 index replacement (ADR-0496)                                                                 |
| `KEYED-001`                                    | §10 rules 2, 3, 7 and 10: opening and finding a child by key                                    |
| `KEYED-002`                                    | §10 rules 4, 5 and 10: the leave of the previous child                                          |
| `KEYED-003`                                    | §10 rules 3 and 4: failures of an open                                                          |
| `KEYED-004`                                    | §10 rules 6, 7 and 9: close, other changes and disposal                                         |
| `KEYED-005`                                    | §10 rules 1 and 8: one call at a time, and reconstruct                                          |
| `SRCH-001`..`SRCH-008`                         | §8, §8.1 and §8.2 source changes, timing and ownership (ADR-0198)                               |
| `SRCH-009`                                     | §8.2 failing predicate or subscriber (ADR-0191)                                                 |
| `SRCH-010`                                     | §8.2 failed post-subscribe reconcile releases the signal (ADR-0232)                             |
| `DISP-001`, `DISP-006`                         | chapter 01 §4 repeated cascades and batch or projection disposal                                |
