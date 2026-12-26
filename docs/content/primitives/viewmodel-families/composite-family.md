# 6.2.6. Composite Family

## 6.2.6.1. When To Use It

Use `CompositeVM<VM>` when the parent owns an ordered homogeneous child list and
one child may be current. Tabs, note lists, result lists, and other "collection
plus selection" workflows belong here.

Use the modeled composite when children are projected from models during
construction instead of being provided directly.

A composite calls its children factory, or `ChildrenModels` for the modeled
composite, once: on the first construct that commits. A later construct or
`reconstruct()` keeps the children (spec 06 §1, §6).

Use `KeyedCompositeVM<TKey, VM>` when each key, such as a tab, a mode or a
selected kind, has its own child that the first use creates. See
[Opening One Child Per Key](#62634-opening-one-child-per-key).

<img src="../../../assets/diagrams/composite-family.svg" alt="Composite Family Deep Dive" class="vmx-diagram" />

<p>
  <a href="../../../assets/diagrams/composite-family.html">HTML</a>
  &middot;
  <a href="../../../assets/diagrams/composite-family.svg">SVG</a>
  &middot;
  <a href="../../../assets/diagrams/composite-family.png">PNG</a>
</p>

## 6.2.6.2. Shape And Ownership

`CompositeVM` adds one core concept on top of a collection container:

- `Current` may be one child or `null`

Everything else follows from that contract: guarded selection helpers,
foreground updates of `IsCurrent`, and optional builder hooks for initial
selection and current-changed callbacks.

Composite implements the selectable extension of the shared
[VM Collection Contract](../vm-collection-contract.md). Its atomic move keeps
the identical child, parent, lifecycle, subscriptions, and `Current` reference.

Every child has one authoritative owning parent. Adding or inserting a child
that belongs to another mutable composite or group atomically removes it from
the old parent first. Duplicate identity and ancestor cycles are rejected. If
the destination attach fails, old membership, index, and selection are restored
without publishing a partial transfer.

The destination and staged old parent stay isolated until commit or rollback.
Structural mutation attempted re-entrantly from an auto-construction or
population hook is rejected before it can invalidate rollback state. A
structural change from another thread during the transaction fails at once
in the same way. Only disposal waits for the transaction to end (ADR-0187). Selection
validation and assignment share the membership gate, and deferred selection
rechecks that the candidate is still a child.

Reverse-order bulk transfers use deterministic reservation ordering. The
transaction rechecks destination disposal after auto-construction before it
commits membership. If
user lifecycle code fails during compensation, VMx surfaces that rollback
failure instead of claiming that lifecycle state was restored exactly
(ADR-0118).

When a failed add, insert, index replacement or population also fails its
lifecycle compensation, the reported failure gives access to the original
operation failure and to the first compensation failure (ADR-0218):

| Flavor     | Reported failure                                                                                                                       |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| C#         | `AggregateException`. `InnerExceptions[0]` is the original failure, and the compensation failures follow in order.                     |
| Python     | the first compensation failure, raised `from` the original failure (`__cause__`).                                                      |
| TypeScript | `ContainerRollbackError`, with the original failure as `cause` and the compensation failure as `rollbackError`.                        |
| Swift      | `ContainerOwnershipError.attachmentFailed` with a `ContainerRollbackError` payload, which has `originalError` and `compensationError`. |
| Rust       | `VmxError::ContainerRollback { original, compensation }`.                                                                              |

Old-parent disposal requested by an attachment hook waits for commit or
rollback. A committed transfer publishes old removal and new addition before a
throwing/result-based flavor surfaces any deferred disposal failure. When
attachment already failed, that earlier error remains primary after rollback
and disposal complete. A lazy population, modeled or not, that already committed stays
materialized rather than evaluating its factory again (ADR-0122).

## 6.2.6.3. Lifecycle And Messaging

The composite owns both child lifecycle and selection messaging:

- `construct()` waits for every child before the composite reports constructed.
  It counts members only: a child removed during the walk does not roll the
  composite back (spec/06 §5.1, ADR-0186)
- `destruct()` clears `Current` before destructing children. The clear opens
  no membership transaction, never waits and is never refused, so it also
  works while another thread adds a child or disposal is pending (spec/06 §5,
  ADR-0173)
- the default destruct and dispose order is unspecified (spec 02 §6). Only
  `DestructOrder(ChildOrder.Reverse)` is guaranteed: it walks the children last
  child first, so a child that depends on an earlier sibling is torn down before
  it (ADR-0161). Construct order does not change, and every child is still
  disposed before the composite, unless the dispose is foreign (spec 02 §7)
- `Current` changes publish the parent `Current` property and the affected
  children's `IsCurrent`
- disposal requested by a current-changed callback is deferred until the
  selection notification finishes and does not deadlock the callback
- `AsyncSelection(true)` routes selection work through the foreground
  dispatcher. The delivery checks the selection again and drops it silently
  when it is no longer valid
- a non-batched move emits one move event with both indices; a batched move is
  represented by the outer reset
- each local collection change is followed by one `CollectionChangedMessage` on
  the composite's hub, and a batch that changes the collection sends one
  `Reset` (ADR-0142)
- a [keyed reconcile](../vm-collection-contract.md#6910-keyed-reconcile) applies
  a snapshot of items in one batch, keeps `Current` while its child stays, and
  disposes the children that it removes (ADR-0451)

Rust background-child settling follows the shared container rule in
[ViewModel Families](index.md#6213-lifecycle-and-messaging).

### 6.2.6.3.1. Selection And Membership Transactions

Selection never opens, joins or waits for a membership transaction, in any
flavor (spec/06 §4.3, ADR-0173). Each selection validates and commits under
the composite's own locks and then publishes:

- **Another thread's add or removal never blocks a selection.** A construct
  hook or another thread can select while an add is still running, and the
  selection neither fails nor waits.
- **A child is selectable once its add admits it.** Selecting a child that an
  add or a population has attached but not admitted raises the non-member
  error. A `CollectionChanged` subscriber can select the child that was just
  added. An add that moves a child from another composite admits it after
  that composite's removal commits, so the child's `IsCurrent` flag always
  matches the new parent's `Current`.
- **The adding thread cannot select before its add commits.** A hook on the
  thread that runs the add gets the "membership transaction in progress"
  error, also for `Current = null`. A failed add therefore leaves `Current`
  unchanged.
- **A disposing composite refuses a non-null selection.** Setting `Current`
  to `null` and deselecting stay legal.
- **Publications can interleave.** Two threads that select at the same time
  can publish their changes in either order.

### 6.2.6.3.2. Restoring The Current Child

The `Current(selector)` hook runs during every construct phase, including the
construct phase of `reconstruct()` (spec/06 §3.2, ADR-0158). Destruct first sets `Current` to
`null` and reports `null` to `OnCurrentChanged`. To restore the last
selection, record only the non-null values and return the last one from the
selector:

<!-- checked-snippet: langs/typescript/tests/unit/compositeRestoreRecipe.test.ts#restore-current -->

```typescript
let lastCurrent: ComponentVM | null = null;
const tabs = CompositeVM.builder<ComponentVM>()
  .name("tabs")
  .services(hub, dispatcher)
  .children(() => [home, settings])
  // Destruct reports null. Record only a real selection.
  .onCurrentChanged((tab) => {
    if (tab !== null) lastCurrent = tab;
  })
  // Runs on every construct, including reconstruct().
  .current(() => lastCurrent)
  .build();
```

- **Record only a real selection.** If the callback also records the `null`
  from destruct, the selector returns `null`, and no child is restored.
- **A removed child is not restored.** If the composite no longer contains the
  recorded child, the selector's result is a silent no-op, and `Current` stays
  `null`.
- **Only committed children are selected.** Another thread's membership
  transaction never makes the assignment raise or wait. A child that another
  add has attached but not yet admitted is not contained yet. The assignment
  is also a no-op while the composite is disposing (spec/06 §3.2, ADR-0165,
  ADR-0173). Every flavor follows these rules, and the assignment is
  synchronous also with `AsyncSelection(true)`.

### 6.2.6.3.3. Asking The Current Child Before A Switch

The library never asks a child before a switch. It does not read `IClosable`
([ADR-0425](../../../../spec/ADRs/0425-composite-leave-guards-stay-application-code.md)).
A view-model that must ask wraps `selectComponent`, for example a dirty
editor that confirms "Discard changes?":

<!-- checked-snippet: langs/typescript/tests/unit/compositeLeaveGuardRecipe.test.ts#composite-leave-guard -->

```typescript
// Ask the current child before leaving it. True when `next` is current.
async function selectGuarded<VM extends ComponentVM>(
  composite: CompositeVM<VM>,
  next: VM,
  canLeave: (current: VM) => Promise<boolean>,
): Promise<boolean> {
  const from = composite.current;
  if (from === next) return true;
  if (from !== null && !(await canLeave(from))) return false; // Refused.
  // A stale answer: the selection moved, or `next` can no longer be selected.
  if (composite.current !== from || !composite.canSelectComponent(next)) {
    return false;
  }
  composite.selectComponent(next);
  return true;
}
```

- **A refusal changes nothing.** `Current` stays on the child that refused.
- **A stale answer changes nothing.** While the guard waited, the selection
  moved, `next` left the composite, or the composite was disposed. The
  recipe returns `false` and does not throw.
- **The first consent wins.** When two switches from the same child overlap,
  the answers that come later are stale.
- **One prompt at a time.** Run `selectGuarded` inside an `AsyncRelayCommand`
  task. The command drops a second start while one runs (spec/04 §10.2).
- **Removal and `close()` do not ask.** They are the application's own
  actions.

The other flavors use the same steps with the names in
[Cross-Language Surface](#6264-cross-language-surface). A `DiscriminatorVM`
route has its own recipe:
[Routes And Leave Guards](specialized/discriminator-vm.md#62936-routes-and-leave-guards).

### 6.2.6.3.4. Opening One Child Per Key

`KeyedCompositeVM<TKey, VM>` replaces a hand-written slot or page container.
`Open(key, create)` selects the child of a key. For a new key, it calls `create`,
adds the child, constructs it while the composite is `Constructed`, and selects it
(spec/06 §10,
[ADR-0452](../../../../spec/ADRs/0452-keyed-composite.md)). By default, the child
that was active before then leaves:

<!-- checked-snippet: langs/typescript/tests/unit/keyedCompositeRecipe.test.ts#keyed-inspector -->

```typescript
const inspector = new KeyedCompositeVM<string, ComponentVM>({ name: "inspector", hub, dispatcher });
inspector.construct();

const tank = inspector.open("tank", createInspector);
inspector.open("tank", createInspector); // the same child: `create` does not run
inspector.open("harvester", createInspector); // `tank` is destructed and disposed
```

With the retention `RetainAll`, every opened child stays until `Close(key)` ends
it:

<!-- checked-snippet: langs/typescript/tests/unit/keyedCompositeRecipe.test.ts#keyed-tabs -->

```typescript
const tabs = new KeyedCompositeVM<string, ComponentVM>({
  name: "tabs",
  hub,
  dispatcher,
  retention: KeyedRetention.RetainAll,
});
tabs.construct();

const map = tabs.open("map", createPage);
tabs.open("log", createPage); // `map` stays a constructed member
tabs.open("map", createPage); // `map` is current again, with its state
tabs.close("log"); // destructs and disposes the page
```

- **A failed open keeps the old child.** The new child is constructed before the
  old one leaves, so both exist for a moment. When `create`, the add or the
  construct fails, the old child stays current, and a new child that nobody owns
  is disposed.
- **A failure after the switch does not undo it.** When the destruct hook of the
  old child fails, `Open` raises that failure, but the new child is already
  current. `TryGet(key)` returns it.
- **The old child is destructed and then disposed.** Its destruct hook runs, which
  a dispose alone would skip. The composite does not wait for the hook of a
  background child.
- **Only `Open` and `Close` end a child.** Setting `Current` disposes nothing, so
  an inactive child can stay also under `DisposeInactive`.
- **Other operations stay available.** A child that `Add` adds has no key. A keyed
  child that `Remove`, `Clear` or a move to another composite takes out loses its
  key, and the caller owns it.
- **A `Disposed` child keeps its key.** A child that disposed itself is still a
  member, and `Open` of its key raises the refusal of the setter. Call `Close(key)`
  first.
- **One call at a time.** An `Open` or a `Close` from `create`, from a hook or from
  another thread is refused while one runs.
- **A reconstruct selects the active key again.** No selector is needed.

Rust wraps a `CompositeVm`. Pass `as_composite().clone()` to a filter or a
forwarding decorator. In C#, use `TryGetActiveKey` when the key is a value type,
because `ActiveKey` then returns the default value when no key is active.
`KEYED-001..KEYED-005` cover the type in all five flavors.

## 6.2.6.4. Cross-Language Surface

| Concept               | C#                                  | Python                               | TypeScript                 | Swift                       | Rust                                  |
| --------------------- | ----------------------------------- | ------------------------------------ | -------------------------- | --------------------------- | ------------------------------------- |
| Type                  | `CompositeVM<VM>`                   | `CompositeVM[VM]`                    | `CompositeVM<VM>`          | `CompositeVM<VM>`           | `CompositeVm<VM>`                     |
| Modeled type          | `CompositeVMOfM<M, VM>`             | `CompositeVMOf[M, VM]`               | `CompositeVMOf<M, VM>`     | `CompositeVMOf<M, VM>`      | `ModeledCompositeVm<M, VM>`           |
| Keyed type            | `KeyedCompositeVM<TKey, VM>`        | `KeyedCompositeVM[K, VM]`            | `KeyedCompositeVM<K, VM>`  | `KeyedCompositeVM<Key, VM>` | `KeyedCompositeVm<K, VM>`             |
| Open a key            | `Open(key, create)`                 | `open(key, create)`                  | `open(key, create)`        | `open(key, create:)`        | `open(key, create)`                   |
| Child of a key        | `TryGet(key)`                       | `get(key)`                           | `get(key)`                 | `get(key)`                  | `get_by_key(&key)`                    |
| Key of `Current`      | `ActiveKey`, `TryGetActiveKey`      | `active_key`                         | `activeKey`                | `activeKey`                 | `active_key()`                        |
| End a key             | `Close(key)`                        | `close(key)`                         | `close(key)`               | `close(key)`                | `close(&key)`                         |
| Selection slot        | `Current`                           | `current`                            | `current`                  | `current`                   | `current()`                           |
| Select a child        | `SelectComponent(vm)`               | `select_component(vm)`               | `selectComponent(vm)`      | `selectComponent(vm)`       | `select_component(&vm)`               |
| Can select a child    | `CanSelectComponent(vm)`            | `can_select_component(vm)`           | `canSelectComponent(vm)`   | `canSelectComponent(vm)`    | `can_select_component(&vm)`           |
| Initial selector hook | `Current(selector)`                 | `current(selector)`                  | `current(selector)`        | `current(selector)`         | `current(selector)`                   |
| Reverse teardown      | `DestructOrder(ChildOrder.Reverse)` | `destruct_order(ChildOrder.REVERSE)` | `destructOrder("reverse")` | `destructOrder(.reverse)`   | `destruct_order(ChildOrder::Reverse)` |

## 6.2.6.5. Example

=== "C#"

    ```csharp
    var tabs = CompositeVM<ComponentVM<TabModel>>.Builder()
        .Name("tab-bar")
        .Services(hub, dispatcher)
        .Children(() => new[] { home, settings })
        .Build();
    ```

=== "Python"

    ```python
    tabs = (
        CompositeVM[ComponentVMOf[TabModel]]
        .builder()
        .name("tab-bar")
        .services(hub, dispatcher)
        .children(lambda: [home, settings])
        .build()
    )
    ```

=== "TypeScript"

    ```ts
    const tabs = CompositeVM.builder<ComponentVMOf<TabModel>>()
      .name("tab-bar")
      .services(hub, dispatcher)
      .children(() => [home, settings])
      .build();
    ```

=== "Swift"

    ```swift
    let tabs = try CompositeVM<ComponentVMOf<TabModel>>.builder()
        .name("tab-bar")
        .services(hub: hub, dispatcher: dispatcher)
        .children { [home, settings] }
        .build()
    ```

=== "Rust"

    ```rust
    let tabs = CompositeVm::<ComponentVm<TabModel>>::builder()
        .name("tab-bar")
        .services(hub, dispatcher)
        .children(move || vec![home.clone(), settings.clone()])
        .build()?;
    ```

Rust ships both `CompositeVm` and `ModeledCompositeVm`. A Rust
`FilteredCompositeVm` takes its cursor
policy at construction (`with_cursor_policy`, `scored_with_cursor_policy`),
exposes `move_first_visible`, `move_last_visible` and `set_wrap` (ADR-0333), and
publishes `changed()` (ADR-0207).

## 6.2.6.6. Common Pitfalls

- Using a composite for recursive trees. `HierarchicalVM` carries the tree
  semantics directly.
- Forgetting that `Current` must always be a contained child or `null`.
- Treating one child identity as simultaneous membership in multiple
  containers. Mutable attachment transfers ownership; aggregate slots must be
  released by replacing or rebuilding the aggregate instead.
- Assuming add-after-construct auto-constructs by default. It does not unless
  `AutoConstructOnAdd(true)` is enabled.
- Updating selection predicates without wiring current-changed triggers into
  commands that depend on selection.

## 6.2.6.7. Related Primitives

- Alternatives: [Group Family](group-family.md) when no child is current;
  [Hierarchical Family](hierarchical-family.md) when children nest to any depth.
- [Group Family](group-family.md)
- [Hierarchical Family](hierarchical-family.md)
- [Command Families](../command-families.md)
- [State & Reactive Helpers](../state-reactive-helpers.md)
- [VM Collection Contract](../vm-collection-contract.md)
