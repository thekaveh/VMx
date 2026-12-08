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

## 6.9.9. Related Primitives

- [Composite Family](viewmodel-families/composite-family.md)
- [Group Family](viewmodel-families/group-family.md)
- [Builders, Collections & Tree Utilities](builders-collections-tree-utilities.md)
- [Specification & Conformance](../specification-conformance.md)
