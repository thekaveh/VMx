# 6.9. VM Collection Contract

## 6.9.1. When To Use It

Depend on the VM collection capability when a consumer needs ordered child
viewmodels but should work with either a selectable `CompositeVM` or a peer-only
`GroupVM`. Typical consumers are UI list adapters, drag-reorder handlers,
collection bridges, and instrumentation.

Use the selectable extension only when the consumer genuinely reads or changes
`Current`. A group deliberately has no placeholder current slot.

## 6.9.2. Capability Shape

The base capability provides:

- count, indexed lookup, and ordered iteration
- collection-change observation
- add, insert, remove, indexed remove, replace, and clear
- `move(from, to)` for an existing child
- a ref-counted batch scope

Selection is layered on top with `Current`, select, deselect, and the selection
predicate.

| Flavor     | Base capability         | Selectable extension              | Move spelling                     |
| ---------- | ----------------------- | --------------------------------- | --------------------------------- |
| C#         | `IVmCollection<VM>`     | `ISelectableVmCollection<VM>`     | `Move(fromIndex, toIndex)`        |
| Python     | `VmCollectionProto[VM]` | `SelectableVmCollectionProto[VM]` | `move(from_index, to_index)`      |
| TypeScript | `IVmCollection<VM>`     | `ISelectableVmCollection<VM>`     | `move(fromIndex, toIndex)`        |
| Swift      | `VMCollection`          | `SelectableVMCollection`          | `move(from:to:)`                  |
| Rust       | `VmCollection<T>`       | `SelectableVmCollection<T>`       | `move_item(from_index, to_index)` |

`CompositeVM` implements the selectable extension. `GroupVM` implements only
the base capability.

## 6.9.3. Move Semantics

Move is an ordering change, not remove plus add:

1. `from` and `to` both address the collection before the move and must be in
   `[0, Count)`.
1. The child occupies `to` afterward; intervening children shift.
1. Equal indices do nothing and emit nothing.
1. Invalid indices raise a catchable flavor-idiomatic bounds error before any
   state or event changes.
1. A successful move emits one `Move` event with the same child in the old and
   new item fields and with both indices.

Inside a batch, a non-no-op move is suppressed with the other granular events
and produces one `Reset` when the outermost batch closes. A same-index move
does not dirty the batch.

## 6.9.4. Identity And Lifecycle Guarantees

Move never reconstructs the child or creates a replacement object. It preserves:

- object identity and consumer subscriptions
- parent wiring
- lifecycle status
- `IsCurrent`
- a composite's `Current` reference
- the auto-construction count

This distinction matters in UI hosts. A reorder keeps component keys, local UI
state, focus, and subscriptions attached to the same VM. Rebuilding a list does
not offer that guarantee.

## 6.9.5. Hub Publication

Both containers also publish their collection changes on their own message hub
(ADR-0142). Each local collection-change event is followed by one
`CollectionChangedMessage` with the same action and positions. In C#, Python, TypeScript and Swift it also carries the same items. No flavor sends a hub `Count` message for a container. A batch sends nothing inside its scope. When the
outermost batch closes after at least one effective change, it sends one
`Reset`. An ownership
transfer sends the old container's `Remove` before the new container's `Add`. A
disposed container and a forwarding wrapper send nothing of their own. A
renderer that only reads the hub can therefore follow both families.

## 6.9.6. TypeScript React Adapter

The `useVmCollection` hook in `@thekaveh/vmx-react` accepts `IVmCollection<VM>`
and can therefore render either family without casts:

```ts
function useVmCollection<VM extends ComponentVMBase>(
  collection: IVmCollection<VM>,
): readonly VM[];
```

The hook subscribes to `collectionChanged` and returns a cached snapshot that
changes identity only after a collection change. A `Move` notification causes
one render with the final order.

## 6.9.7. Common Pitfalls

- Adding `Current` to a generic collection adapter. That needlessly excludes
  groups and reintroduces the cast this capability removes.
- Implementing reorder as remove/add. Observers see a transient absence and may
  clear selection or run parent/lifecycle logic.
- Accepting an insertion endpoint (`to == Count`). Move targets existing final
  positions, so both indices are strictly less than `Count`.
- Treating a same-index move as a batch mutation. It is a true no-op.

## 6.9.8. Conformance And Decisions

ADR-0085 records the design. `COL-032..039` prove the capability split, both
directions, no-op and invalid bounds, invariant preservation, batch behavior,
and auto-construction interaction in all five flavors.

ADR-0375 records that VMx ships no windowed-activation package (§6.9.9).

## 6.9.9. Windowed Activation For Large Lists

VMx has no virtualization in core (ADR-0005) and ships no windowed-activation
package ([ADR-0375](../../../spec/ADRs/0375-no-windowed-activation-package.md)).
The host already knows what is visible: its list virtualizer gives a range, and
a game's culling gives a set of entities. Keep a constructed view-model only for
those keys:

<!-- checked-snippet: langs/typescript/tests/unit/windowedActivationRecipe.test.ts#windowed-activation -->

```typescript
/**
 * Keeps one constructed view-model per active key. The host passes the keys
 * it shows: the visible range plus overscan, or the culled set of a map, plus
 * any pinned key such as the selection. A released view-model is destructed
 * and kept for reuse; it is disposed only when the spare pool is full.
 */
class WindowedActivation<K, M> {
  readonly #active = new Map<K, ComponentVMOf<M>>();
  readonly #spare: ComponentVMOf<M>[] = [];
  readonly #create: (model: M) => ComponentVMOf<M>;
  readonly #modelOf: (key: K) => M;
  readonly #maxSpare: number;

  constructor(options: {
    readonly create: (model: M) => ComponentVMOf<M>;
    readonly modelOf: (key: K) => M;
    readonly maxSpare: number;
  }) {
    this.#create = options.create;
    this.#modelOf = options.modelOf;
    this.#maxSpare = options.maxSpare;
  }

  /** The view-model of an active key, if it has one. */
  get(key: K): ComponentVMOf<M> | undefined {
    return this.#active.get(key);
  }

  get activeCount(): number {
    return this.#active.size;
  }

  /** Makes exactly `keys` active. A key that stays active keeps its view-model. */
  show(keys: Iterable<K>): void {
    const next = new Set(keys);
    for (const [key, vm] of [...this.#active]) {
      if (next.has(key)) continue;
      this.#active.delete(key);
      vm.destruct();
      if (this.#spare.length < this.#maxSpare) this.#spare.push(vm);
      else vm.dispose();
    }
    for (const key of next) {
      if (this.#active.has(key)) continue;
      const model = this.#modelOf(key);
      const reused = this.#spare.pop();
      const vm = reused ?? this.#create(model);
      try {
        if (reused !== undefined) vm.model = model;
        vm.construct();
      } catch (error) {
        vm.dispose();
        throw error;
      }
      this.#active.set(key, vm);
    }
  }

  dispose(): void {
    for (const vm of this.#active.values()) vm.dispose();
    for (const vm of this.#spare) vm.dispose();
    this.#active.clear();
    this.#spare.length = 0;
  }
}
```

<!-- checked-snippet: langs/typescript/tests/unit/windowedActivationRecipe.test.ts#windowed-activation-use -->

```typescript
const rowsInView = new WindowedActivation<number, Row>({
  // A list of 1,000 rows: only the rows in view have a view-model.
  create: (row) => new ComponentVMOf({ name: `row-${row.id}`, model: row, hub, dispatcher: NullDispatcher.INSTANCE }),
  modelOf: (id) => rows[id]!,
  maxSpare: 4,
});
```

- **Active keys come from the host.** Pass the visible keys plus overscan. Add
  pinned keys, such as the selection, so they stay active off screen.
- **Stable keys.** A key that stays active keeps its view-model. When the host
  reuses a slot for a new item, put a generation in the key (slot plus creation
  tick), or the new item receives the old view-model.
- **Reuse instead of churn.** A released view-model is destructed and kept in a
  small spare pool; the next new key sets its `model` and constructs it.
  Destruct is reversible; only a full pool disposes.
- **One owner per set.** Each view (list, minimap, side panel) keeps its own
  `WindowedActivation`. A view-model is never shared between two sets.

This recipe runs as `langs/typescript/tests/unit/windowedActivationRecipe.test.ts`.

## 6.9.10. Keyed Reconcile

Use a keyed reconcile when live data arrives as a new snapshot of items, and each
row must keep its view-model. It makes the children equal the items, matched by
key: it removes the children without an item, moves and updates the known ones,
and creates the new ones.

| Flavor     | Call                                                                     |
| ---------- | ------------------------------------------------------------------------ |
| C#         | `collection.Reconcile(items, itemKey, childKey, create, update)`         |
| Python     | `reconcile(collection, items, item_key=, child_key=, create=, update=)`  |
| TypeScript | `reconcile(collection, items, { itemKey, childKey, create, update })`    |
| Swift      | `try collection.reconcile(items, itemKey:, childKey:, create:, update:)` |
| Rust       | `collection.reconcile(&items, item_key, child_key, create, update)?`     |

The [patterns catalog](patterns-and-anti-patterns.md) shows a complete example.

- **One `Reset`.** All changes run in one batch. The collection publishes nothing
  when its members and their order stay, so a call for each update is cheap for
  its observers.
- **Identity.** A kept child keeps its instance, its subscriptions and `Current`.
- **Removed children are disposed.** This differs from `remove`, which only
  detaches a child. The disposal follows the `Reset`. To keep a removed child, give
  it another owner in a callback.
- **New children.** They follow `AutoConstructOnAdd`. Without it, they stay
  `Destructed`, as after any add.
- **Failures.** Duplicate keys, a disposed collection and a nested reconcile are
  refused before any change. A failure in `create` or `update` stops the call. The
  changes made so far stay, and the call raises that failure.
- **Not from a change handler.** A reconcile that a collection-change subscriber of
  the same collection starts is refused. Defer it until the outer call returns.

ADR-0451 records the design, spec 06 §4.5 states the rules, and
`COMP-067..COMP-069` cover them in all five flavors.

## 6.9.11. Related Primitives

- [Composite Family](viewmodel-families/composite-family.md)
- [Group Family](viewmodel-families/group-family.md)
- [Builders, Collections & Tree Utilities](builders-collections-tree-utilities.md)
- [Specification & Conformance](../specification-conformance.md)
