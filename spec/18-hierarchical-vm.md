# 18 — `HierarchicalVM<TModel, TVM>`

A **first-class recursive tree-structured ViewModel**. Each node may contain
children of the same VM type. Use for domains that are natively recursive: file
directories, comment threads, org charts, nested taxonomies, decision trees.

See [ADR-0028](ADRs/0028-hierarchical-vm.md) for the design rationale and the
six resolved design questions.

## 1. Overview

`HierarchicalVM<TModel, TVM>` is a recursive specialization of the VM hierarchy.
Each instance carries a `Model` (the domain payload), a lazy or eager list of
`Children` of the same concrete VM type, and structural metadata (`Parent`,
`Depth`, `Path`, `IsRoot`, `IsLeaf`, `IsFirst`, `IsLast`).

Unlike manually recursing `CompositeVM<M, VM>` (chapter 06), `HierarchicalVM`
provides:

- built-in parent / depth / path bookkeeping,
- depth-first construction order without implied child-lifetime ownership,
- hub messages for structural mutations,
- clean integration with `walk`/`walk_expanded` (chapter 13) and opt-in
  capability composition (chapter 14).

## 2. Shape

`HierarchicalVM<TModel, TVM>` is a recursive generic type. `TVM` is the concrete
subclass; the recursive constraint is enforced per flavor (ADR-0028 §3 item 2).
Swift's compiler rejects the self-referential bound, so Swift binds only
`TVM: AnyObject`.

Rust has no subclassing, so Rust `HierarchicalVm<M, N = ()>` takes a node-data
type `N` in place of `TVM` (ADR-0202). The concrete node type is
`HierarchicalVm<M, N>`. `parent()`, `children()`, `path()`, the children
factory and `attach_many` use that type, and `node_data()` returns the node's
own `N`. A consumer keeps per-node state in `N`, with interior mutability for
state that changes, and adds node methods through an extension trait. `N` is
`Send + Sync + 'static`. It must not hold a strong handle to its own node or an
ancestor, because that handle forms a reference cycle.

```
HierarchicalVM<TModel, TVM>:
    Model    : TModel                  # per-node domain model
    Parent   : TVM?                    # null when IsRoot
    Children : IReadOnlyList<TVM>      # lazy by default; eager via constructor option
    Depth    : int                     # 0 for root; Parent.Depth + 1 otherwise
    Path     : IReadOnlyList<TVM>      # materialized snapshot: root, …, self
    IsRoot   : bool                    # Parent is null
    IsLeaf   : bool                    # Children.Count == 0
    IsFirst  : bool                    # Parent.Children[0] == self (false when IsRoot)
    IsLast   : bool                    # Parent.Children[^1] == self (false when IsRoot)

    AddChild(child)      -> void       # attach a detached child or transfer one (§7)
    RemoveChild(child)   -> void       # detach a child; no-op for a non-child (§7)
    ReparentChild(child) -> void       # attach or transfer; reports Reparented (§7)
    InvalidateChildren() -> void       # drop this node's materialized child cache
    InvalidateSubtree() -> void        # drop this node + materialized descendants
    IsChildrenMaterialized : bool      # true when this node holds a child cache (§4.1)
    MaterializedSubtree() -> IReadOnlyList<TVM>  # this node, then materialized descendants (§4.1)
    AttachMany(items, selectors, policy) -> BatchAttachResult<TVM>
    ParkedAttachCount : int            # pending missing-parent nodes on root
```

`Model` is the per-node domain model; the recursive-children factory function is
supplied by the consumer at construction time. A node reports `Type` `Component`
(chapter 01 §1.3).

Example tree (three levels):

```mermaid
graph TD
    Root["Root (Depth=0, IsRoot=true)"]
    A["A (Depth=1)"]
    B["B (Depth=1)"]
    AA["AA (Depth=2, IsLeaf=true)"]
    AB["AB (Depth=2, IsLeaf=true)"]
    BA["BA (Depth=2, IsLeaf=true)"]
    Root --> A
    Root --> B
    A --> AA
    A --> AB
    B --> BA
```

### 2.1 `HierarchicalVMBuilder<M, VM>`

`HierarchicalVMBuilder<M, VM>` follows the builder rules of chapter 10
(ADR-0035). `Build()` requires `Model`, `ChildrenFactory`, and
`Services(hub, dispatcher)`. C#, Python, TypeScript, and Swift also require the
VM factory (`VmFactory` / `vm_factory` / `vmFactory`); Rust has no VM factory
(ADR-0404).

A missing required field raises `BuilderValidationException` (C#),
`BuilderValidationError` (Python, TypeScript, Swift), or
`VmxError::BuilderValidation` (Rust). The message names the missing field.

The optional fields default to `Hint == ""`, `Name == typeof(TVM).Name` (or
the flavor-idiomatic equivalent), and `EagerChildren == false`. The root's
children therefore materialize lazily on first access (§4). Repeated identical `Build()`
calls produce independent root nodes that share the configured `Model`,
`Hint`, and eager or lazy children policy.

## 3. Construction order

**Depth-first.** A parent's `Status` transitions to `Constructed` only after
every child that its construction constructs has reached `Constructed`; this
preserves the invariant "children exist before parent reports ready". This
construction coordination does not imply ownership: disposing a hierarchical
node does not dispose, destruct, detach, reparent, or otherwise manage its
children. Destructing a node does not destruct its children either; only eager
construction cascades. Consumers own child lifetimes unless they register
cleanup explicitly through the ordinary owned-resource surface.

**Eager construction uses the child walk.** Eager construction constructs the
direct children through the child-transition walk of chapter 02 §6.1
(ADR-0258), and the walk follows its rules for those children:

- It skips a `Disposed` child, and calls no lifecycle operation on it (`HIER-045`).
- It joins a child that is already `Constructing`, and does not start it again.
- It stops when the node is disposed, and starts no later child (`LIFE-015`).
- It waits for a child that is still `Constructing`. The node stays `Constructing`
  until that child settles, and it reaches `Constructed` only after every child has.
- If a child fails, the node rolls back to its prior status (chapter 02 §2.5).

A lazy node's `construct()` constructs none of its children, materialized or not;
only an eager node constructs its children. A node with un-materialized children is
`Constructed` once it has called `construct()` itself. First access to `Children`
builds the lazy children and sets their parents. It does not construct them.

Sequence for a two-level eager tree:

```mermaid
sequenceDiagram
    participant Root
    participant A
    participant AA
    Root->>A: construct()
    A->>AA: construct()
    AA-->>A: Constructed
    A-->>Root: Constructed
    Note over Root: All children Constructed → Root transitions to Constructed
```

## 4. Lazy vs eager children

Default: **lazy.** `Children` is materialized on first access by invoking the
children factory delegate.

Factory hydration is a snapshot/preflight/commit transaction (ADR-0127). The
complete result is materialized before mutation and MUST contain only distinct,
detached object identities. A null-like entry, duplicate identity, this node or
one of its ancestors, or any node with a non-null parent rejects the complete
snapshot.

Rejection installs no cache, changes no parent/path state, publishes
no message, and a later access retries the factory.

A valid snapshot is cached
in factory order and its parent backpointers are assigned silently. Factory
hydration never transfers a node; use `AddChild` for explicit transfer.
If the factory re-enters a structural operation on its receiver, including
add, remove, reparent, batch attach, or cache invalidation, the complete
hydration attempt is rejected with the same no-mutation/no-message guarantee.
The cache remains empty and a later access retries the factory.

Swift exposes fallible `tryChildren()` and Rust exposes `try_children()` for
this validation result. Their existing `children` accessors delegate and fail
fast on invalid factory output for source compatibility. Swift `isLeaf` and
Rust `is_leaf` read those accessors and follow the same rule. C#, Python, and
TypeScript use their ordinary invalid-operation errors. The tree utilities
`walk`, `walk_expanded`, and `find` read the fallible accessors in Swift and
Rust, so they report the error in every flavor and never fail fast
(chapter 13 §6.1, ADR-0170).

Constructor option `eagerChildren=true` (C# / TS) / `eager_children=True`
(Python) / `eagerChildren: true` (Swift) / builder method
`eager_children(true)` (Rust) flips a node to **eager**: its `construct()`
materializes and constructs its children, depth first. The option applies to
each node separately, so the entire tree is materialized at construct time when
every node is eager; a children factory usually passes the option on to the
nodes it creates. Eager mode is required if the consumer wants depth-first
construction to apply to the whole tree at startup.

### 4.1 Reading the materialized tree

A node is *materialized* when it holds a child cache. A factory hydration, an
eager `construct()` or a structural call installs the cache, and
`InvalidateChildren` drops it (§5). Two public reads report the materialized
state without loading the tree: a check that reports whether the node holds a
child cache, and `MaterializedSubtree()`, which lists the node and its
materialized descendants. Each flavor spells them in its own idiom (ADR-0006,
ADR-0337). The reads follow four rules:

1. `IsChildrenMaterialized` is true if and only if the node holds a child cache:
   false before the first read, after `InvalidateChildren`, and after a rejected
   hydration (§4).
1. `MaterializedSubtree()` returns the node first, then its materialized
   descendants in the `walk` order of §9, as a new list on each call. A later
   structural change does not change a list returned before.
1. Neither read calls a children factory, constructs a node or publishes a
   message. A change of `IsChildrenMaterialized` publishes nothing of its own:
   hydration stays silent (§4), and invalidation publishes only the `Children`
   change (§5).
1. A disposed node answers both reads, and its disposed descendants are in the
   list.

## 5. Child-cache invalidation

Lazy `Children` are cached after first materialization. Consumers that need to
refresh a node's children explicitly call:

- `InvalidateChildren` / `invalidate_children` / `invalidateChildren` — drops
  this node's materialized child cache. The next `Children` access invokes the
  children factory again. Calling it before materialization is a no-op.
- `InvalidateSubtree` / `invalidate_subtree` / `invalidateSubtree` — applies the
  same invalidation to this node and all currently materialized descendants, at
  any depth.

Invalidation is a cache refresh operation, not a structural remove. It does not
publish `TreeStructureChangedMessage`; instead it publishes
`PropertyChangedMessage("Children")` (or the flavor-idiomatic property name) for
the node whose cache was dropped so subscribers can re-read. The dropped
children are detached silently: their parent becomes null, and no per-child
`Parent` message is published. The §7 `Parent` message rule applies to
structural mutations, not to invalidation.

Time-to-live refresh is deferred. A future TTL contract can build on the
scheduler and `DelayedTask` of chapter 11 §6 (ADR-0219). Explicit invalidation is
the cache refresh rule.

## 6. Key-aware batch attachment

`AttachMany` / `attach_many` / `attachMany` ingests out-of-order node windows
without turning ordinary hydration anomalies into exceptions. Each call
requires:

- `keyOf(node)` — a stable, non-null, hashable identity key;
- `parentKeyOf(node)` — the desired parent key, or the root sentinel;
- `onMissingParent` — `park` (default) or `reject`.

Python, TypeScript, Swift, and Rust use `None` / `null` for the root sentinel.
C# uses `BatchParentKey<TKey>.Root`, rather than null, so value-type and
reference-type keys have the same type-safe surface.

The receiver first resolves its structural root. A root-sentinel item becomes a
direct child of that root even when the method was invoked on a descendant.
The operation indexes the root and all **already-materialized** descendants; it
MUST NOT invoke a lazy children factory merely to build the index.

The first materialized node or active candidate for a key is authoritative.
Later same-key items are returned in `duplicates` with
`DuplicateExistingKey` / `DuplicateBatchKey`; they never replace or reparent the
authoritative node. An item already attached outside the indexed tree is
rejected as `AlreadyAttached` and its original links remain unchanged. An incoming item
that is the same instance as the candidate that holds its key is skipped with no report;
its candidate reports it once (ADR-0281).

An active candidate also claims the key of every node in its own materialized
subtree: the descendants that the candidate's already-materialized child lists
reach. Reading these keys MUST NOT invoke a children factory. The claims follow
the candidate's own key, in depth-first pre-order. If a descendant key is in the
index, the candidate is rejected as `DuplicateExistingKey`. If a descendant key
equals an earlier claim in the batch, including one from the same subtree, the
candidate is rejected as `DuplicateBatchKey`. A rejected candidate is returned
in `duplicates`, is not attached, and keeps its subtree unchanged. A `keyOf`
failure on a descendant rejects the candidate as `SelectorFailed`, and a parked
candidate stays parked, as for its own selectors (ADR-0212). An item that is
itself a node of an earlier candidate's materialized subtree is attached outside
the indexed tree. It is rejected as `AlreadyAttached`, not as a duplicate, so
the batch order does not change its rejection.

Candidates are scanned repeatedly in input order. A candidate attaches when
its parent is in the index. When it attaches, the candidate and every node of
its materialized subtree join the index at once, so a later candidate can name
any of them as its parent. Scanning stops at a fixpoint. This resolves
arbitrary child-before-parent chains and preserves relative input order among
siblings. Previously parked items precede new input in the active scan.

`AddChild` reads the children of the target parent before it appends the
candidate, so a lazy parent runs its factory (§4). Those factory children do not
join the index during that batch. A candidate whose parent key names one of
them stays unresolved, and the next batch, which indexes them as materialized
descendants, can resolve it. A key that a factory child shares with a candidate
is not detected, as for every unmaterialized subtree (ADR-0212).

The structured result contains:

```
BatchAttachResult<TVM>:
    Added       : IReadOnlyList<TVM>
    Duplicates  : IReadOnlyList<TVM>
    Orphans     : IReadOnlyList<TVM>
    Rejections  : IReadOnlyList<BatchAttachRejection<TVM>>

BatchAttachRejection<TVM>:
    Item    : TVM
    Reason  : DuplicateExistingKey | DuplicateBatchKey | AlreadyAttached |
              MissingParent | Cycle | SelectorFailed | AttachmentFailed
    Detail  : string?  # diagnostic only; never required for branching
```

Every non-added active item has one rejection entry. `Orphans` contains only
items whose parent key is absent from the index at the fixpoint. Parent-key
cycles are reported as `Cycle`, are not orphans, and are never retained. A
candidate whose parent-key chain reaches a node of its own materialized subtree
is in a cycle.

With `park`, new missing-parent items are retained in a structural-root-owned
pending list and retried before the next batch. With `reject`, they are returned
but not retained. Already-parked items remain parked until resolved, terminally
rejected, or the root is disposed. `ParkedAttachCount` exposes the pending count;
root disposal clears it. When `AddChild` or `ReparentChild` links a structural root
that has parked items, the items move, in order, to the parked list of the receiver's
structural root after the link succeeds. A failed link moves nothing, and a batch that
rolls the attach back returns them. Items that move during a batch wait for the next
batch, and an item that the same batch attaches leaves the parked list (ADR-0281).

A disposed receiver, a disposed structural root, or a disposed parent follows
§7.1.

Duplicates, missing parents, cycles, already-attached items, selector failures,
and underlying attachment failures MUST NOT abort the batch. Successful nodes
use the existing `AddChild` path, preserving parent/path/message invariants. If
that path fails unexpectedly after beginning mutation, VMx rolls the child-list
and parent link back before returning `AttachmentFailed`.

## 7. Hub messages

Two messages flow on `IMessageHub`:

- **`PropertyChangedMessage`** — emitted when the node's parent changes
  (`HIER-010`), when its child cache is invalidated (§5), and for each name a
  subclass publishes through the hub-publishing helper of its base class
  (C# `NotifyPropertyChanged`, Python `_notify_property_changed`, TypeScript
  and Swift `_notifyPropertyChanged`, Rust `notify_property_changed`).
  `PropertyName` follows chapter 03 §2.1: the parent change publishes
  `"HierarchicalParent"` in C# (ADR-0009 §2.4) and `"parent"` in Python,
  TypeScript, Swift and Rust; invalidation publishes `"Children"` in C# and
  `"children"` in the other flavors.
- **`TreeStructureChangedMessage`** (defined in §8) — emitted on structural
  mutations: add, remove, or reparent of descendants.

A structural call changes the child lists and the parent link first, then sends
its `TreeStructureChangedMessage` on the receiver's hub, and then the moved
child's `Parent` `PropertyChangedMessage` on the child's hub. A structural call
that a subscriber makes during either send is legal, and its messages follow.
Structure messages therefore leave each hub in the order of the changes they
describe, so a consumer that applies them in hub order matches `Children`. A
call that rolls back sends neither message (`HIER-049`, ADR-0284).

Structural mutators MUST reject operations that would corrupt the tree:
reparenting a node under itself or under one of its own descendants (an
ancestor cycle) raises the flavor's standard invalid-operation error
(`InvalidOperationException` / `ValueError` / `Error`; Swift reports
`HierarchyError.invalidReparent`, thrown by `reparentChild` and returned as
`.failure` by `addChild`, and Rust returns `Err(VmxError::InvalidArgument)`),
leaves the tree
unchanged, and publishes no message (HIER-018; added in v2.5.0 via
ADR-0037 — previously the cycle silently corrupted `Depth`/`Path`/`walk`).

`AddChild` is an attach-or-transfer operation, not a raw list append. It MUST
preflight the same cycle rule before mutation. Adding an existing child of the
same parent is a no-op. Adding a child owned by another parent atomically
removes the identity-equal entry from the old parent's children, appends it to
the new parent, updates the parent/path state, and publishes one `Reparented`
message from the new parent. Adding a detached child publishes `Added`. On any
rejection or attachment failure, both parent collections and the child's parent
reference remain unchanged. Swift reports `AddChild` rejection through its
idiomatic `Result`; Rust uses `VmxResult`; the other flavors throw their
standard invalid-operation error (ADR-0105).

`RemoveChild(child)` first materializes the receiver's children (§4). It finds
`child` in `Children` by identity, not by equality. If `child` is not a child of
the receiver, the call changes nothing else and publishes no message. Otherwise
it removes `child`, sets the child's parent to null, publishes one
`TreeStructureChangedMessage` with `Change == Removed` and `Index` equal to the
child's old index, and publishes the child's parent `PropertyChangedMessage`
(`HIER-010`).

`ReparentChild(child)` runs the same attach-or-transfer path as `AddChild`, with
the same cycle check and the same failure rules. It always reports
`Change == Reparented` with `Index == -1`, also for a detached child. A child
that already belongs to the receiver is a no-op and publishes nothing.

### 7.1 Disposed nodes (spec v3.30)

Disposal freezes a node's child list. From the moment a node's `Status` is
`Disposed`, these rules apply (ADR-0190, `HIER-041`):

- `AddChild`, `RemoveChild`, `ReparentChild`, `InvalidateChildren`,
  `InvalidateSubtree` and `AttachMany` on the disposed node refuse. They refuse
  also where the call would otherwise do nothing.
- `AddChild` and `ReparentChild` on a live node refuse when the child's
  current parent is disposed. The child stays in that parent.
- `AttachMany` also refuses when the structural root is disposed. On a live
  root, a candidate whose parent is disposed gets an `AttachmentFailed`
  rejection (§6). It is not parked and is not an orphan.
- `InvalidateSubtree` on a live node skips each disposed descendant. That node
  keeps its cache and publishes nothing. The call still visits that node's
  materialized children.

A refused call changes no child list, parent link, path, cache or parked item,
and it publishes no message. It reports the refusal on the channel that a
structural re-entry uses (§4):

| Flavor     | `AddChild`, `RemoveChild`, `ReparentChild`                                                                  | `AttachMany`                                         | `InvalidateChildren`, `InvalidateSubtree` |
| ---------- | ----------------------------------------------------------------------------------------------------------- | ---------------------------------------------------- | ----------------------------------------- |
| C#         | throw `ObjectDisposedException`                                                                             | throws `ObjectDisposedException`                     | throw `ObjectDisposedException`           |
| Python     | raise `RuntimeError`                                                                                        | raises `RuntimeError`                                | raise `RuntimeError`                      |
| TypeScript | throw `Error`                                                                                               | throws `Error`                                       | throw `Error`                             |
| Swift      | `addChild` and `removeChild` return `.failure(.disposed)`; `reparentChild` throws `HierarchyError.disposed` | returns each item as an `attachmentFailed` rejection | return without a change                   |
| Rust       | return `Err(VmxError::Disposed)`                                                                            | returns each item as an `AttachmentFailed` rejection | return without a change                   |

The rules cover only a disposed node's own child list. A live node can still
remove, transfer or invalidate a disposed child. A read of `Children` on a
disposed node still materializes lazy children silently (§4), and disposal
still never detaches a child (§3). In Rust, a dispose on another thread can
land after a call's check; the call then completes as if the dispose came
after it.

## 8. `TreeStructureChangedMessage`

```
TreeStructureChangedMessage:
    Source   : HierarchicalVM          # the node whose subtree changed
    Change   : Added | Removed | Reparented
    Affected : HierarchicalVM          # the node added/removed/reparented
    Index    : int                     # Added: the new index in Children
                                       # Removed: the old index in Children
                                       # Reparented: always -1
```

## 9. Integration

- **`walk` / `walk_expanded`** (chapter 13): `HierarchicalVM` is a natural input.
  `walk` yields depth-first descendants including the root. Order is
  `parent → children[0] → children[0].children[0] → … → children[1] → …`.
- **`ExpandableState`** (chapter 05 §8, ADR-0015): consumers may compose the
  non-generic `ExpandableState` to expose `IExpandable`. `walk_expanded`
  (chapter 13 §5, §6) then skips the children of a collapsed node. Rust
  composes it with `HierarchicalVm::compose_expansion` (ADR-0207). Expansion
  does not materialize children: they materialize on first `Children` access,
  or at construct time with the eager option (§4). `HierarchicalVM` does NOT auto-implement
  `IExpandable` — per ADR-0028 §3.6 and ADR-0010, capabilities are opt-in.
- **`SearchableState`** (chapter 06 §8, ADR-0014): consumers may compose
  `SearchableState<TVM>` to provide a filtered view of a tree. The filter
  operates on the materialized portion.
- **`ModeledCrudCommands`** (chapter 06 §7, ADR-0016): tree mutations (Create /
  Update / Delete on a node's children) compose with the existing
  `CreateNewCommand`, `UpdateCurrentCommand`, `DeleteCurrentCommand` helpers.

## 10. Tree selection

Tree attachment does not set a node's container back-reference (chapter 05
§6.1), so a node that only a tree holds cannot be selected: its inherited
`CanSelect()` is false and `Select()` does nothing. A tree node MAY also be
the child of one `CompositeVM` or `GroupVM`. That container is its only owner
(ADR-0107), and its ownership and selection rules apply: the node can be the
composite's `Current`, and `IsCurrent` reads that composite. The tree link
stays non-owning (ADR-0105): removing the node from the container, or
disposing the container, does not detach it from its tree parent
(ADR-0401). A consumer that needs one current node per tree composes the
opt-in `TreeSelection` helper on a tree node, its **root** (ADR-0164). The
helper adds no `HierarchicalVM` member and implements no capability on the
nodes. Rust refuses the add of a node that has a tree parent with
`InconsistentParent`, and a tree attach of a node that a container holds
(ADR-0401, ADR-0470).

```
TreeSelection<TVM>:                     # constructed on a root node
    Current        : TVM?               # null when nothing is selected
    CanSelect(node) -> bool
    Select(node)   -> void              # rejects a node that CanSelect rejects
    Clear()        -> void
    CurrentChanged : Observable<TVM?>   # emits on every effective change
    Dispose()      -> void
```

| Flavor     | Type                         | Change stream                                                            | Rejection                      |
| ---------- | ---------------------------- | ------------------------------------------------------------------------ | ------------------------------ |
| C#         | `TreeSelection<TModel, TVM>` | `IObservable<TVM?> CurrentChanged`                                       | `InvalidOperationException`    |
| Python     | `TreeSelection[TVM]`         | `current_changed: Observable[TVM \| None]`                               | `ValueError`                   |
| TypeScript | `TreeSelection<TVM>`         | `currentChanged: Observable<TVM \| null>`                                | `Error`                        |
| Swift      | `TreeSelection<TModel, TVM>` | `currentChanged: AnyPublisher<TVM?, Never>`                              | `TreeSelectionError.notInTree` |
| Rust       | `TreeSelection<M, N = ()>`   | `current_changed() -> ReadOnlyValueStream<Option<HierarchicalVm<M, N>>>` | `VmxError::InvalidArgument`    |

Swift's `select(_:)` throws (ADR-0053), and Rust's `select` returns a
`VmxResult<()>`.

A `TreeSelection` has exactly one root; there is no forest scope (ADR-0447). A
consumer that needs one current node across several top-level nodes adds them as
children of one hidden root node and constructs the helper on that root. Its
owning VM refuses the hidden root as a current value and lists the children of the
hidden root as its roots. `Path` and `Depth` of each node then count the hidden
root. When the top-level nodes cannot share a parent, the consumer composes one
helper per root and calls `Clear()` on the others when one of them selects.

### 10.1 Members of the selectable tree

`CanSelect(node)` is true iff all of these hold:

1. the helper is not disposed;
1. walking `Parent` links from `node` reaches the root (the root itself
   qualifies); and
1. no node on that path, from `node` to the root, is `Disposed`.

A non-null `Parent` exists only while the node is in that parent's
materialized child list (§4, §5, §7). So the walk visits only the root's
materialized tree. `CanSelect` and `Select` never invoke a children factory
and never read `Children`.

`Select(node)` first checks `CanSelect(node)`. When the check fails, the call
raises the error in the table above, and `Current` keeps its value. This plays
the role of COMP-009 for trees, but only C#, Python and TypeScript raise the
same error as a `CompositeVM` does: Swift's `CompositeVM` throws
`CompositeMembershipError` and Rust's returns `VmxError::NonChild`. When the
check passes, `node` becomes current; selecting the current node again does
nothing. So a current node that left the tree before the helper cleared it is
rejected too. `Clear()` sets `Current` to null. `Select` and `Clear` do nothing
after `Dispose`.

### 10.2 Leaving the tree

`Current` becomes null when the current node leaves the root's selectable
tree:

- the node or one of its ancestors is removed (`RemoveChild`);
- the node or one of its ancestors is transferred to a parent outside the
  tree, including a parent in another tree on another hub;
- an ancestor's child cache is invalidated (§5), which leaves the dropped
  nodes live with a null parent; or
- the node or one of its ancestors is disposed. A disposed ancestor stays in
  the tree, because node disposal does not detach (§3).

A move inside the tree keeps the selection.

The helper detects these events by watching the path from the current node to
the root. Each event is published on its own hub by a node on that path: the
moved node publishes its `Parent` change (§7), the invalidated node publishes
its `Children` change (§5), and the disposed node publishes its status change
(chapter 02). On any message from a node on the path, the helper repeats the
§10.1 check. It clears the selection when the check fails, and it watches the
new path when the check passes. Spec §7 gains no message from the old parent.
The helper clears when it receives the message, so inside a hub transaction
(chapter 03 §3.3) the clear happens when the hub delivers it. A path node on a
hub that delivers nothing, such as a null or disposed hub, cannot be watched.

### 10.3 Change stream and ownership

`CurrentChanged` emits the new `Current`, or null, once for every effective
change. It does not replay a value to a new subscriber. A call or an event
that leaves `Current` unchanged emits nothing.

Every subscriber receives the changes in the order they happened, and the
last value it receives is the final `Current`. A subscriber may call `Select`
or `Clear` while it receives a value. The helper then finishes delivering that
value to every subscriber before it delivers the new one.

A subscriber that fails while it receives a value or the completion does not stop the
delivery to the other subscribers, and it stays attached. A `Select`, `Clear` or `Dispose`
call is a call-fed delivery, and a clear that a hub message causes is stream-fed (chapter
03 §3.6, ADR-0277).

The helper publishes nothing to a message hub. The VM that owns it forwards
`CurrentChanged` to its own property-change notification (chapter 14 rule 6),
as with `ExpandableState` (chapter 05 §8).

The helper owns its hub subscriptions. `Dispose()` releases them, sets
`Current` to null without emitting, and completes the change stream. It runs
every step and rethrows the first failure; Rust resumes the first panic.
After disposal the helper is inert, and a second `Dispose()` does nothing.
Disposing the helper never disposes or detaches a node.

The helper follows the threading model of its tree. The Rust helper is
`Send + Sync`, like `HierarchicalVm<M, N>`. In the other flavors the helper, like
the tree, is used from one thread.

### 10.4 Selection does not navigate

`Select` and `Clear` change only the helper. They do not materialize, expand,
construct or move a node, do not change any node's `IsCurrent`, and publish no
hub message. A host maps `Current` to a route or a detail view.

## 11. Conformance

Chapter 12 §25 holds the `HIER` IDs. The table maps each ID to the rules of
this chapter, and chapter 12 states the behavior of each ID.

| IDs                                                                    | Rules                                                      |
| ---------------------------------------------------------------------- | ---------------------------------------------------------- |
| `HIER-001`..`HIER-006`                                                 | §2 shape                                                   |
| `HIER-007`, `HIER-008`, `HIER-031`, `HIER-032`                         | §4 lazy vs eager children and factory hydration (ADR-0127) |
| `HIER-009`                                                             | §3 construction order                                      |
| `HIER-010`, `HIER-011`, `HIER-049`                                     | §7 hub messages, §8 `TreeStructureChangedMessage`          |
| `HIER-012`..`HIER-014`                                                 | §9 integration                                             |
| `HIER-015`..`HIER-017`                                                 | §2.1 `HierarchicalVMBuilder<M, VM>` (ADR-0035)             |
| `HIER-018`                                                             | §7 structural mutators (ADR-0037, ADR-0105)                |
| `HIER-019`..`HIER-022`                                                 | §5 child-cache invalidation                                |
| `HIER-023`..`HIER-030`, `HIER-042`..`HIER-044`, `HIER-047`, `HIER-048` | §6 key-aware batch attachment (ADR-0212, ADR-0281)         |
| `HIER-033`..`HIER-040`                                                 | §10 tree selection (ADR-0164)                              |
| `HIER-052`                                                             | §10 tree node as a container child (ADR-0401)              |
| `HIER-041`                                                             | §7.1 disposed nodes (ADR-0190)                             |
| `HIER-045`                                                             | §3 eager construction uses the child walk (ADR-0258)       |
| `HIER-046`                                                             | §10.3 subscriber failures (ADR-0191, ADR-0277)             |
| `HIER-050`, `HIER-051`                                                 | §4.1 reading the materialized tree (ADR-0337)              |
| `HIER-053`                                                             | §2 shape (chapter 01 §1.3, ADR-0465)                       |
