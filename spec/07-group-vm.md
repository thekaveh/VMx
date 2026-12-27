# 07 — GroupVM

`GroupVM<VM>` is a container of peers — children with no selection. It is
`CompositeVM<VM>` without the `Current` slot and without the child-selection
methods (`select_component`, `deselect_component`, `can_select_component`). It
keeps `SelectCommand`, `DeselectCommand`, `SelectNextCommand` and
`SelectPreviousCommand` from the `IComponentVM` baseline (§1).

## 1. Members

```
GroupVM<VM> : IVmCollection<VM>:
    # IComponentVM members:
    Name, Hint, Type=Group, IsCurrent, IsConstructed, Status,
    SelectCommand, DeselectCommand, SelectNextCommand, SelectPreviousCommand,
    ReconstructCommand, can_construct/construct/..., can_select/select/...

    # IList<VM>:
    Add, Remove, Insert, RemoveAt, Replace, Clear, Move, BatchUpdate,
    Count, indexer, iterator, CollectionChanged
```

Differences from `CompositeVM<VM>`:

- No `Current` property.
- No `select_component`, `deselect_component`, `can_select_component` —
  children are peers, not selectable from a group-level slot.

The `GroupVM` itself retains `SelectCommand` and `DeselectCommand` from the
`IComponentVM` baseline — they operate on the group's own selection state within
its parent (if any), not on the children. `SelectNextCommand` and
`SelectPreviousCommand` are likewise inherited but their predicates always
return `false`, since a group has no internal navigation slot to advance.
Children added to a `GroupVM` are peers: their inherited `can_select` /
`CanSelect` / `canSelect` predicate MUST return `false` while the parent is the
group, and their inherited select command MUST be disabled. Calling `select()` /
`Select()` on such a child is a no-op.

The shared non-selecting collection capability is defined in chapter 01 §1.4
and ADR-0085. Group implements that complete capability but does not implement
the selectable extension. `Move(from, to)` validates both pre-move indices,
emits one `Move` event with the same child and both indices, and preserves
identity, parent, lifecycle, subscriptions, and auto-construction state.
Like a composite, a group publishes each effective collection change to its
hub as a `CollectionChangedMessage` sent by the group, after the local event
(chapter 01 §1.4, ADR-0142, `GRP-012`). Once its disposal is requested or
deferred, it publishes nothing, also for a change whose local event it has
delivered (ADR-0190, `COMP-049`). An index replacement raises and publishes a
`Remove`, then an `Add`, at the same index, as in chapter 06 §4 (`COMP-070`).

### 1.1 Atomic child ownership transfer (spec v3.21)

Group membership follows chapter 06 §4.2 exactly:

1. **Transfer.** An add or insert of a child that another mutable composite
   or group owns removes the child from the old membership first. The
   transfer does not destruct or dispose the child. Duplicate identity and
   self/ancestor cycles fail before mutation.
1. **Rollback.** Replacement and lazy population are transactional under the
   destination/old-parent isolation rules in chapter 06 §4.2. Failure restores
   the old parent, index, selection state (if the old parent is a composite),
   parent link, population retryability, and membership event stream.
1. **Compensation failure.** A lifecycle compensation failure is surfaced
   rather than swallowed, as qualified by ADR-0118. The reported failure gives
   access to the original failure and to the first compensation failure, with
   the error shapes of chapter 06 §4.2.
1. **Background child.** A failed attempt can start a background child that
   is still `Constructing` at the rollback. That child is destructed once its
   construct settles at `Constructed` with no parent (ADR-0218, `GRP-017`).
1. **Disposal during a transfer.** Disposal requested while an old-parent
   transfer is staged follows chapter 06 §4.2 and ADR-0122. The commit or
   rollback reaches a stable membership boundary before the old parent
   snapshots and cascades its children.
1. **Another thread's transaction.** A membership change never waits for
   another thread's membership transaction of the group. While any thread
   holds the transaction, these changes fail before mutation: `Add`,
   `Insert`, index replacement, population, transfer detach, `Remove`,
   `RemoveAt` and `Clear`. The errors are those of chapter 06 §4.2 (ADR-0187,
   `GRP-016`).
1. **Publication.** A group mutator holds the membership transaction through its
   publication, as chapter 06 §4.2 says, and `Move` is a membership change there.
   A nested structural call on the group made during that publication fails before
   it mutates anything (ADR-0264, `GRP-018`).

### 1.2 Membership changes after disposal (spec v3.30)

A disposed group refuses `add`, `remove`, `clear` and `move` as chapter 06 §4.4
states, with the same per-flavor results (ADR-0285, `COMP-057`).

## 2. Children construction orchestration

Identical to `CompositeVM`: `construct()` waits for every child to reach
`Constructed`; `destruct()` waits for every child to reach `Destructed`. Both
walks skip a child that is `Disposed` (chapter 02 §6, ADR-0189). The order in
which children are visited is unspecified by default.

A group built with `DestructOrder(ChildOrder.Reverse)` (spec v3.30, ADR-0161)
destructs and disposes its children in reverse child order, last child first,
as chapter 06 §5 says for composites. This covers the destruct phase of
`reconstruct()`. The option does not change `construct()`. The default, `Insertion`,
keeps the current behavior, and every reference implementation walks the
children first child first. For a dispose that is not foreign, every child is
disposed before the group publishes `Disposed` (`LIFE-013`). A foreign dispose
publishes `Disposed` first (chapter 02 §7).

## 3. Builder

The builder accepts:

- `children : () -> Iterable<VM>` (factory, evaluated once, on the first
  `construct()`; a built group has no children before then, ADR-0204).
- `DestructOrder : ChildOrder` (optional, default `Insertion`; §2, ADR-0161).

The modeled variant (if needed) follows the same pattern as `CompositeVM<M, VM>`.
Only the non-modeled variant currently ships.

`GroupVM<VM>` may also be built with the additive positional-options form
(`Create`/`create` — see `10-builders.md §7`), which validates the same required
fields (`name`, services, `children`) and produces an identical VM. Its
optional destruct-order field matches the builder setter.

## 4. Auto-construct on add (spec v1.1)

A group built with `AutoConstructOnAdd(true)` MUST automatically call
`construct()` on any child added via `Add` / `Insert` after the group reaches
`Constructed`, completing the child's transition BEFORE the `CollectionChanged`
event fires. The default is `false`. A child added while the group is still
`Constructing` is started and joined by the construct walk, as in chapter 06
§5.1.

The construct walk of a group counts members only, and its commit step
follows chapter 06 §5.1 (ADR-0186). A child removed before the walk reaches
it, or while the walk waits on it, does not roll the group back. An add after
the commit step follows the add-after-`Constructed` rule (`GRP-015`).

A child added before the walk's snapshot is started by the add or by the walk,
whichever starts it first; the other side joins it or leaves it, as chapter
06 §5.1 says. An add marks its start attempt done only after it ends its
membership transaction, so the group publishes `Constructed` outside that
transaction (ADR-0218).

## 5. Batch updates (spec v1.1)

A group MUST expose an idiomatic scoped batch API: a returned disposable /
context-manager handle, or a callback-taking method whose scope is the callback
invocation. While at least one batch scope is active, mutations MUST NOT raise
individual `CollectionChanged` events. When the outermost scope completes
normally, if any mutations occurred a single
`CollectionChanged(action=Reset)` MUST be raised, followed by one hub
`CollectionChangedMessage(action=Reset)`; nothing is published inside the
scope or for a batch without mutations (`GRP-013`). Nested batches are
ref-counted. The outermost completion raises the `Reset` and its hub message while
it holds the membership transaction. If a transaction is already open when the batch
completes, the `Reset` is deferred until it ends (chapter 06 §4.1, ADR-0266). When the
operation that ends the transaction failed, its own failure is raised, and a failure of the
deferred `Reset` goes to the stream-fed route of chapter 03 §3.6 rule 4 (ADR-0408).

A same-index move is not a mutation and does not dirty the batch. A non-no-op
move inside a batch contributes to the one outer `Reset`. `Clear()` on an empty
group is not a mutation either: it raises no event and publishes nothing
(ADR-0292).

## 6. Search / filter (spec v2.0)

A group MAY opt into search/filter via the same `SearchableState` helper
documented in `06-composite-vm.md` §"Search / filter". Behavior is identical
in the group context; only the conformance IDs differ (`GRP-007..GRP-010`).

## 7. Conformance

Chapter 12 §9 and §21 hold the `GRP` IDs, and §20 holds the shared `COMP` IDs.
The table maps each ID to the rules of this chapter, and chapter 12 states the
behavior of each ID.

| IDs                             | Rules                                                                |
| ------------------------------- | -------------------------------------------------------------------- |
| `GRP-001`, `GRP-002`, `GRP-011` | §1 members                                                           |
| `GRP-003`, `GRP-004`            | §2 children construction orchestration                               |
| `GRP-005`                       | §4 auto-construct on add                                             |
| `GRP-006`                       | §5 batch updates                                                     |
| `GRP-007`..`GRP-010`            | §6 search / filter                                                   |
| `GRP-012`, `GRP-013`            | §1 and §5 hub publication (ADR-0142)                                 |
| `GRP-014`                       | §2 `DestructOrder` (ADR-0161)                                        |
| `GRP-015`                       | §2 and §4 the construct walk counts members only                     |
| `GRP-016`, `GRP-017`            | §1.1 atomic child ownership transfer (ADR-0187, ADR-0218)            |
| `GRP-018`                       | §1.1 publication, §5 batch exit                                      |
| `GRP-019`                       | §5 batch exit after a failed operation (ADR-0408)                    |
| `COMP-038`..`COMP-041`          | §1.1 transfer, rejection and rollback (chapter 06 §4.2)              |
| `COMP-049`                      | §1 disposal during publication (ADR-0190)                            |
| `COMP-057`                      | §1.2 membership changes after disposal (chapter 06 §4.4)             |
| `DISP-001`, `DISP-006`          | chapter 01 §4 repeated cascades and batch-handle disposal (ADR-0084) |
