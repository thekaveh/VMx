# 6.2.7. Hierarchical Family

## 6.2.7.1. When To Use It

Use `HierarchicalVM<TModel, TVM>` when the domain is intrinsically recursive:
folders, notebooks, comment threads, taxonomies, or any tree whose nodes need
parent, depth, and path semantics.

This family exists so you do not have to manually recurse a `CompositeVM` and
rebuild tree bookkeeping in every app.

<img src="../../../assets/diagrams/hierarchical-family.svg" alt="Hierarchical Family Map" class="vmx-diagram" />

<p>
  <a href="../../../assets/diagrams/hierarchical-family.html">HTML</a>
  &middot;
  <a href="../../../assets/diagrams/hierarchical-family.svg">SVG</a>
  &middot;
  <a href="../../../assets/diagrams/hierarchical-family.png">PNG</a>
</p>

## 6.2.7.2. Shape And Ownership

A hierarchical node owns its `Model` and its structural metadata: `Parent`,
`Depth`, `Path`, `IsRoot`, and `IsLeaf`. It does not own the lifetimes of its
`Children`. Destructing or disposing a node does not destruct, dispose, detach,
or reparent its children; only eager construction cascades (spec 18 §3). The
consumer owns child lifetimes: dispose a subtree explicitly (§6.2.7.4), or
register cleanup through the owned-resource helper.

A disposed node keeps its children, but it refuses every structural call:
add, remove, reparent, batch attach, and cache invalidation. A transfer out of
a disposed node refuses too. To reuse a child, move it before you dispose its
parent (spec 18 §7.1).

A consumer `TVM` subclass adds per-node fields and methods. Rust has no
subclassing, so `HierarchicalVm<M, N = ()>` takes a node-data type `N`.
`parent()`, `children()` and `path()` return `HierarchicalVm<M, N>`, and
`node_data()` returns the node's own `N`. An extension trait adds node
methods (ADR-0202).

Children are lazy by default. Eager mode applies per node. An eager node
constructs its children depth-first. The whole tree is eager only when every
node is eager.

The structural root also owns a small pending set for `attachMany` batch
hydration. Pending nodes are not part of `Children` until their selected parent
is materialized.

**Values inherited from ancestors.** A value that a node inherits, such as
"shown when the node and every ancestor are visible", is a read through `path`.
VMx ships no cached helper for it (ADR-0435):

<!-- checked-snippet: langs/typescript/tests/unit/hierarchicalInheritedValueRecipe.test.ts#inherited-value -->

```typescript
/** A layer is shown only when it and every ancestor are visible. */
function isShown(layer: LayerVM): boolean {
  // `path` runs from the root to `layer`, inclusive: one step per ancestor.
  return layer.path.every((node) => node.visible);
}
```

The read costs one step per ancestor and always uses the current parents, so a
move needs no rewiring. A view reads the value again when any node on the path
changes `visible` or its `parent`. When an ancestor moves, only that ancestor
announces it, so follow the messages of every node on the path, not only those
of the node that the view shows.

## 6.2.7.3. Lifecycle And Messaging

The important differences from manual recursive composites are:

- a lazy node constructs none of its children; only an eager node does
- structural mutations publish `TreeStructureChangedMessage`
- cache invalidation publishes property-changed for the children property

The family integrates directly with the tree walkers `walk` and
`walk_expanded` (flavor-idiomatic spellings). See
[Builders, Collections & Tree Utilities](../builders-collections-tree-utilities.md).
When a walk reaches a node whose children factory returns invalid output, it
reports the error and leaves the node retryable. Swift walks throw
`HierarchyError.invalidFactoryOutput`, Rust walks return the error in a
`VmxResult`, and the other flavors raise the `children` error. Only the Swift
and Rust `children` and `isLeaf` / `is_leaf` accessors stop the process on such
output (spec 13 §6.1). Swift `tryChildren()` and Rust `try_children()` return the
error instead. `isLeaf` and `is_leaf` have no checked form: to test for a leaf
without stopping the process, call `tryChildren()` or `try_children()`; an empty
success means a leaf.

Every node needs the application hub and dispatcher. A node built without them
publishes its tree and property messages to a private hub that no binding
observes. `HierarchicalVMBuilder` requires both. A subclass passes its services
to the children that its factory creates:

<!-- checked-snippet: langs/typescript/tests/unit/hierarchicalServicesRecipe.test.ts#hierarchical-services -->

```typescript
interface NavItem {
  title: string;
  children: NavItem[];
}

class NavNodeVM extends HierarchicalVM<NavItem, NavNodeVM> {
  constructor(model: NavItem, hub: IMessageHub, dispatcher: IDispatcher) {
    super({
      model,
      hub,
      dispatcher,
      // Each child gets the same services, so its messages reach `hub`.
      childrenFactory: (parent) =>
        parent.model.children.map((item) => new NavNodeVM(item, hub, dispatcher)),
    });
  }
}
```

C#, Python, and Swift require the services. The TypeScript raw constructor still
accepts a node without them, but that form is `@deprecated`, and
`@thekaveh/vmx` 4.0 requires both. Rust's `HierarchicalVm::new` builds a private hub; use
`with_children_factory` to pass the application hub (ADR-0009).

**Reordering siblings.** A node only appends a child; it has no insert or
move (ADR-0432). To move a child among its siblings, remove the siblings from
the first changed position on and add them back in the new order:

<!-- checked-snippet: langs/typescript/tests/unit/hierarchicalMoveChildRecipe.test.ts#move-child -->

```typescript
/**
 * Moves `child` to `toIndex` among its siblings. A node only appends a child
 * (ADR-0432), so the siblings from the first changed position on are removed
 * and added back in the new order. A removal clears a selection at or below
 * a removed node, so the node that was current is selected again.
 */
function moveChild<T extends HierarchicalVM<unknown, T>>(
  parent: T,
  child: T,
  toIndex: number,
  selection?: TreeSelection<T>,
): void {
  const before = [...parent.children];
  const order = before.filter((node) => node !== child);
  if (order.length === before.length) throw new Error("child is not a child of parent");
  if (!Number.isInteger(toIndex) || toIndex < 0 || toIndex > order.length) {
    throw new RangeError(`toIndex ${toIndex} is outside 0..${order.length}`);
  }
  order.splice(toIndex, 0, child);
  const first = order.findIndex((node, index) => node !== before[index]);
  if (first < 0) return;
  const current = selection?.current ?? null;
  const tail = order.slice(first);
  for (const node of tail) parent.removeChild(node);
  for (const node of tail) parent.addChild(node);
  if (selection !== undefined && current !== null && selection.current === null &&
    selection.canSelect(current)) {
    selection.select(current);
  }
}
```

Each removed sibling publishes `Removed` and each re-added one `Added`, with
a `Parent` change for both. The status of a moved node does not change. The
removal clears a `TreeSelection` at or below a moved node, so the recipe
selects that node again; `currentChanged` emits null and then the node. The
same steps apply in every flavor.

## 6.2.7.4. Disposing A Subtree

To dispose a node with its materialized descendants, walk the subtree
depth-first. The recipe below disposes children before their parent, keeps
going after a failed node, and rethrows the first failure, as spec 02 §7
requires of a container. It is TypeScript; the same walk applies in every
flavor.

<!-- checked-snippet: langs/typescript/tests/unit/hierarchicalSubtreeDisposalRecipe.test.ts#dispose-subtree -->

```typescript
interface DisposableTreeNode {
  materializedSubtree(): readonly DisposableTreeNode[];
  dispose(): void;
}

/** Disposes a node's materialized subtree, children first. */
function disposeSubtree(node: DisposableTreeNode): void {
  let failed = false;
  let firstError: unknown;
  const attempt = (action: () => void): void => {
    try {
      action();
    } catch (error) {
      if (!failed) {
        failed = true;
        firstError = error;
      }
    }
  };
  for (const member of [...node.materializedSubtree()].reverse()) {
    attempt(() => member.dispose());
  }
  if (failed) throw firstError;
}
```

The recipe reads `materializedSubtree()`, so it never calls a children factory:
a lazy level that was never shown stays unloaded. It reaches only the current
children. A node that was reparented into another tree is no longer in this
subtree. A node that `invalidateChildren` drops stays live with a null parent.
The caller disposes each dropped node. To keep references to those nodes, read
`children` before you invalidate the cache.

## 6.2.7.5. Progressive Batch Hydration

Use `attachMany` / `AttachMany` / `attach_many` when windows can overlap or
arrive out of order. The consumer supplies the domain key and parent-key
selectors; VMx owns fixpoint ordering, deduplication, orphan policy, and the
existing parent/path/message invariants.

```ts
const result = canvasRoot.attachMany(windowNodes, {
  keyOf: (node) => node.model.id,
  parentKeyOf: (node) => node.model.parentId, // null means canvasRoot
  onMissingParent: MissingParentPolicy.Park,
});

for (const rejection of result.rejections) {
  diagnostics.record(rejection.item, rejection.reason);
}
```

The root indexes only itself and already-materialized descendants, so batch
attachment never expands a lazy subtree just to search for a parent. It scans
the active nodes to a fixpoint: a parent added later in the input unlocks its
earlier children on the next pass, while sibling order remains the original
input order.

A batch item can carry a prebuilt subtree. When the item attaches, its
materialized descendants join the index too, so a later item can name any of
them as its parent. If a descendant key is already in the tree or claimed
earlier in the batch, the whole item is a duplicate and stays detached. A node
of that subtree submitted in the same batch is `AlreadyAttached`, in either
order. Children that a lazy parent's factory creates during the batch join the
index on the next call (ADR-0212).

The result separates `added`, `duplicates`, `orphans`, and typed `rejections`.
Same-key nodes never replace an existing VM. `park` retains only genuine
missing-parent items for the next call; `reject` returns them without retaining
them. Cycles, already-attached nodes, and selector/attachment failures are
terminal structured results rather than batch-stopping exceptions. Disposing
the root clears its parked set.

**Bulk loads.** Each node that `addChild` or `attachMany` attaches publishes a
tree message and the child's `parent` message. A hub transaction
(`hub.batch(...)`) defers these messages but delivers every one. To load many
nodes with one message, put the new data where the children factory reads it and
call `invalidateChildren()` once. The node publishes one `children` property
change, and the next read of `children` builds the new list silently. A node
whose `children` were never read publishes nothing, because it has no list to
drop. The dropped nodes are detached, not disposed, so dispose them yourself
(§6.2.7.4). There is no structural batch scope and no tree membership source for
`AggregateChangeStream` (ADR-0433). A React view follows a node's children with
`useVmChildren`.

Consumers still adapt domain facts that the generic tree must not own, such as
forest roots, alias parent IDs, and creation of registered domain nodes.

**Reloading by key.** A node has no lookup by key, and `attachMany` never
updates a node it already holds (ADR-0434). To apply a full snapshot of keyed
records without losing node instances, keep your own map from key to node and
let it, not a children factory, own the nodes:

<!-- checked-snippet: langs/typescript/tests/unit/hierarchicalKeyedReloadRecipe.test.ts#keyed-reload -->

```typescript
/**
 * Keeps one node per key below `root` and applies a full snapshot of records
 * in place (ADR-0434). A known key keeps its node and is updated; a changed
 * parent key moves the node; an unknown key creates a node; a missing key
 * removes its node and disposes it. A record whose parent key is not in the
 * snapshot is detached and kept. New siblings append at the end, and siblings
 * keep their order. Each key appears once in a snapshot.
 */
class KeyedFolderTree {
  readonly #nodes = new Map<string, FolderVM>();

  constructor(
    private readonly root: FolderVM,
    private readonly create: (record: FolderRecord) => FolderVM,
  ) {}

  get(id: string): FolderVM | undefined {
    return this.#nodes.get(id);
  }

  apply(records: readonly FolderRecord[]): void {
    // 1. Order the records from the top down, before any change. A parent is
    //    placed first, so a node never moves below its own descendant, also
    //    when a parent and a child change places.
    const present = new Set(records.map((record) => record.id));
    const order: FolderRecord[] = [];
    const children = new Map<string, FolderRecord[]>();
    for (const record of records) {
      const siblings = record.parentId === null ? undefined : children.get(record.parentId);
      if (record.parentId === null || !present.has(record.parentId)) order.push(record);
      else if (siblings === undefined) children.set(record.parentId, [record]);
      else siblings.push(record);
    }
    // The loop also reaches the records that it appends.
    for (const record of order) {
      for (const child of children.get(record.id) ?? []) order.push(child);
    }
    if (order.length !== records.length) throw new Error("the snapshot has a parent cycle");
    // 2. Create, update and place each node. `addChild` does nothing when the
    //    node already has this parent, and it moves a node that has another one.
    for (const record of order) {
      let node = this.#nodes.get(record.id);
      if (node === undefined) this.#nodes.set(record.id, (node = this.create(record)));
      else node.title = record.title;
      if (record.parentId === null) this.root.addChild(node);
      else if (present.has(record.parentId)) this.#nodes.get(record.parentId)!.addChild(node);
      else node.parent?.removeChild(node);
    }
    // 3. Detach every missing node first, then dispose them, so no removal
    //    runs on a disposed parent.
    const gone = [...this.#nodes].filter(([id]) => !present.has(id));
    for (const [, node] of gone) node.parent?.removeChild(node);
    for (const [id, node] of gone) {
      node.dispose();
      this.#nodes.delete(id);
    }
  }
}
```

Use the key, or another value that never changes, as the node's model, and keep
the fields that change as properties of the node. An unchanged snapshot
publishes nothing. A `TreeSelection` follows a moved node and clears when its
node is removed. To defer the messages of one reload, wrap `apply` in
`hub.batch(...)`. The same steps apply in every flavor.

### 6.2.7.5.1. Tool-Call Traces

A trace of tool calls is a tree whose step records arrive in batches, often a
child before its parent. Attach each batch with `attachMany` and the `Park`
policy, so a step waits until its parent arrives. A later record for a known
step id is an update: set a property such as `stepStatus` on the existing node.
`attachMany` never replaces a node, and a second node for an id is a duplicate.
Every view-model already has a lifecycle `status`, so the step's own state needs
another name.

Handle two cases yourself. A step in a cycle is rejected for good, so forget it
and dispose it. A waiting step is not in the tree yet, so dispose it with the
trace, together with the attached steps.

<!-- checked-snippet: langs/typescript/tests/unit/conversationTraceRecipes.test.ts#tool-call-trace -->

```typescript
interface StepRecord {
  readonly id: string;
  readonly parentId: string | null;
  readonly tool: string;
  readonly status: "running" | "done" | "failed";
}

/** A tool-call step. A later record for its id updates `stepStatus`. */
class StepVM extends HierarchicalVM<StepRecord, StepVM> {
  #stepStatus: StepRecord["status"];

  constructor(model: StepRecord, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ model, hub, dispatcher, childrenFactory: () => [] });
    this.#stepStatus = model.status;
  }

  get stepStatus(): StepRecord["status"] {
    return this.#stepStatus;
  }

  set stepStatus(value: StepRecord["status"]) {
    if (value === this.#stepStatus) return;
    this.#stepStatus = value;
    this._notifyPropertyChanged("stepStatus");
  }
}

/** Builds the step tree from records that arrive in batches, in any order. */
class TraceVM extends ComponentVMBase {
  readonly root: StepVM;
  readonly #steps = new Map<string, StepVM>();

  constructor(hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "trace", hub, dispatcher });
    const record: StepRecord = { id: "trace", parentId: null, tool: "", status: "running" };
    this.root = new StepVM(record, hub, dispatcher);
    this.#steps.set(record.id, this.root);
    // A node never disposes its children. The map holds every step, waiting ones too.
    this.own(() => this.#steps.forEach((step) => step.dispose()));
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  ingest(records: readonly StepRecord[]): BatchAttachResult<StepVM> {
    const fresh: StepVM[] = [];
    for (const record of records) {
      const known = this.#steps.get(record.id);
      if (known !== undefined) {
        known.stepStatus = record.status; // Never attach a second node for an id.
        continue;
      }
      const step = new StepVM(record, this.hub, this._dispatcher);
      this.#steps.set(record.id, step);
      fresh.push(step);
    }
    const result = this.root.attachMany(fresh, {
      keyOf: (step) => step.model.id,
      parentKeyOf: (step) => step.model.parentId,
      onMissingParent: MissingParentPolicy.Park,
    });
    for (const { item, reason } of result.rejections) {
      // A step whose parent has not arrived waits for a later batch.
      if (reason === BatchAttachRejectionReason.MissingParent) continue;
      // Any other rejection is final. Forget the step, so a corrected record can attach.
      this.#steps.delete(item.model.id);
      item.dispose();
    }
    return result;
  }
}
```

## 6.2.7.6. Tracking A Current Node

A node that only a tree holds has no container, so its inherited `select()`
does nothing; a node that a composite also holds can be that composite's
`Current` (spec 18 §10). To track one current node per tree, compose a
`TreeSelection` on the tree's root (spec 18 §10, ADR-0164). It holds one
current node:

- Only a node that reaches the root through its parent links can be selected.
  No node on that path may be disposed. The check reads parent links only, so
  it never loads lazy children.
- Selecting any other node raises the flavor's invalid-operation error and
  keeps the current node.
- The selection clears by itself when the current node leaves the tree:
  removal, a transfer to another tree, invalidation of an ancestor, or
  disposal of the node or an ancestor. A move inside the tree keeps it.
- `currentChanged` emits the new node or null once per change, in order, even
  when a subscriber selects again while it receives a value. The helper
  publishes nothing to the hub, so the owning VM forwards the stream to its
  own property notification.
- Selection does not navigate. It does not expand, load, construct or mark a
  node.
- The owner disposes the helper. Disposal releases its hub subscriptions and
  completes the stream. It never disposes a node.

```ts
const selection = new TreeSelection<NotebookVM>(root);
const forward = selection.currentChanged.subscribe(() =>
  this._notifyPropertyChanged("current"),
);
selection.select(report); // report must be in root's materialized tree
root.removeChild(reportsFolder); // report leaves the tree: current is null
```

The helper watches the hubs of the nodes between the current node and the
root. Every leave-tree event is published by a node on that path, on its own
hub. So a transfer to a tree on another hub also clears the selection.

A `TreeSelection` has one root (ADR-0447). For several top-level nodes, such as
the windows of a canvas, add them as children of one hidden root node and
construct the selection on that root. The owning VM refuses the hidden root as a
current value, as the TypeScript notes showcase does in
`examples/typescript/react/notes-showcase/src/viewmodels/notebooksRootVM.ts`.
`path` and `depth` then count the hidden root, so a breadcrumb or an indentation
skips it. When the top-level nodes cannot share a parent, keep one selection per
root and clear the others when one of them selects.

### 6.2.7.6.1. Branching Conversations

A conversation with edits and regenerated replies is a tree of messages. A reply
is a child of the message it answers. An edit or a regenerated reply is a new
child of the same parent, so the earlier branch stays. A `TreeSelection` holds
the shown message, and the shown thread is its `path`.

VMx has no active-path helper
([ADR-0441](../../../../spec/ADRs/0441-no-active-path-helper.md)). `path` is a
snapshot, so the owner publishes `thread` on each `currentChanged`. A map from
each message to the last message shown below it lets a branch switch return to
the place where the user left that branch.

<!-- checked-snippet: langs/typescript/tests/unit/conversationTraceRecipes.test.ts#conversation-branches -->

```typescript
interface Message {
  readonly role: "system" | "user" | "assistant";
  readonly text: string;
}

/** A message. Its replies, and the edits of a reply, are its children. */
class MessageVM extends HierarchicalVM<Message, MessageVM> {
  constructor(model: Message, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ model, hub, dispatcher, childrenFactory: () => [] });
  }
}

/** A branching conversation and the thread it shows. */
class ConversationVM extends ComponentVMBase {
  readonly root: MessageVM;
  readonly #selection: TreeSelection<MessageVM>;
  /** The last message shown below each message, so a branch switch returns to it. */
  readonly #lastShown = new Map<MessageVM, MessageVM>();

  constructor(system: Message, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "conversation", hub, dispatcher });
    this.root = new MessageVM(system, hub, dispatcher);
    // A node never disposes its children, so this view-model disposes every message.
    // Owned resources go last to first, so this runs after the selection ends.
    this.own(() => this.root.materializedSubtree().forEach((node) => node.dispose()));
    this.#selection = this.own(new TreeSelection<MessageVM>(this.root));
    this.own(this.#selection.currentChanged.subscribe(() => this._notifyPropertyChanged("thread")));
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  /** The shown thread, from the root to the current message. */
  get thread(): readonly MessageVM[] {
    return this.#selection.current?.path ?? [this.root];
  }

  /** Adds a reply under `parent` and shows it. An edit is a reply to the same parent. */
  reply(parent: MessageVM, message: Message): MessageVM {
    const node = new MessageVM(message, this.hub, this._dispatcher);
    parent.addChild(node);
    this.show(node);
    return node;
  }

  show(node: MessageVM): void {
    this.#selection.select(node);
    for (const above of node.path) this.#lastShown.set(above, node);
  }

  /** The zero-based index of `node` among its siblings, and their count. */
  position(node: MessageVM): { index: number; count: number } {
    const siblings = node.parent?.children ?? [node];
    return { index: siblings.indexOf(node), count: siblings.length };
  }

  /** Shows the next (+1) or previous (-1) sibling branch, at its last shown message. */
  switchBranch(node: MessageVM, step: 1 | -1): void {
    const { index, count } = this.position(node);
    const sibling = node.parent?.children[(index + step + count) % count];
    if (sibling !== undefined) this.show(this.#lastShown.get(sibling) ?? sibling);
  }
}
```

## 6.2.7.7. Cross-Language Surface

| Concept               | C#                                   | Python                               | TypeScript                           | Swift                                   | Rust                                       |
| --------------------- | ------------------------------------ | ------------------------------------ | ------------------------------------ | --------------------------------------- | ------------------------------------------ |
| Core type             | `HierarchicalVM<TModel, TVM>`        | `HierarchicalVM[TModel, TVM]`        | `HierarchicalVM<TModel, TVM>`        | `HierarchicalVM<TModel, TVM>`           | `HierarchicalVm<M, N = ()>`                |
| Per-node state        | `TVM` subclass fields                | `TVM` subclass fields                | `TVM` subclass fields                | `TVM` subclass fields                   | `node_data()` on `N`                       |
| Builder               | `HierarchicalVMBuilder<TModel, TVM>` | `HierarchicalVMBuilder[TModel, TVM]` | `HierarchicalVMBuilder<TModel, TVM>` | `HierarchicalVM<TModel, TVM>.builder()` | `HierarchicalVm::builder()`                |
| Node-type builder     | `VmFactory(...)`                     | `vm_factory(...)`                    | `vmFactory(...)`                     | `vmFactory { ... }`                     | `HierarchicalVmBuilder::with_node_data(n)` |
| Eager flag            | `EagerChildren(true)`                | `eager_children(True)`               | `eagerChildren(true)`                | `eagerChildren(true)`                   | `eager_children(true)`                     |
| Invalidate subtree    | `InvalidateSubtree()`                | `invalidate_subtree()`               | `invalidateSubtree()`                | `invalidateSubtree()`                   | `invalidate_subtree()`                     |
| Batch attach          | `AttachMany(...)`                    | `attach_many(...)`                   | `attachMany(...)`                    | `attachMany(...)`                       | `attach_many(...)`                         |
| Root parent key       | `BatchParentKey<TKey>.Root`          | `None`                               | `null`                               | `nil`                                   | `None`                                     |
| Parked count          | `ParkedAttachCount`                  | `parked_attach_count`                | `parkedAttachCount`                  | `parkedAttachCount`                     | `parked_attach_count()`                    |
| Current node          | `TreeSelection<TModel, TVM>`         | `TreeSelection[TVM]`                 | `TreeSelection<TVM>`                 | `TreeSelection<TModel, TVM>`            | `TreeSelection<M, N = ()>`                 |
| Checked children read | `Children` (throws)                  | `children` (raises)                  | `children` (throws)                  | `tryChildren()`                         | `try_children()`                           |
| Materialized check    | `IsChildrenMaterialized`             | `is_children_materialized`           | `isChildrenMaterialized`             | `isChildrenMaterialized`                | `is_children_materialized()`               |
| Materialized subtree  | `MaterializedSubtree()`              | `materialized_subtree()`             | `materializedSubtree()`              | `materializedSubtree()`                 | `materialized_subtree()`                   |

## 6.2.7.8. Example

The Python Textual and TypeScript React Notes Workspace showcases build their
notebooks tree from `HierarchicalVM` nodes. Each `NotebooksRootVM` keeps a
hidden root node and a `TreeSelection` for the current notebook. The C# and
Swift showcases do **not** subclass `HierarchicalVM`: each `NotebooksRootVM`
owns a flat notebook collection plus `roots` / `childrenOf` / `walk` projections
and republishes `TreeStructureChangedMessage`. The Rust TUI companion keeps a
plain `NotebooksVm` list instead.

Use `HierarchicalVM` when the VM graph should actually be recursive:

These concise examples show the canonical builder path per flavor. C#, Swift,
and TypeScript use `TestNode`, a minimal `HierarchicalVM` subclass that each
snippet assumes, as their concrete recursive node;
Python passes `HierarchicalVM` itself to `vm_factory(...)` for plain nodes.

=== "C#"

    ```csharp
    var root = HierarchicalVMBuilder<string, TestNode>.Empty
        .Model("root")
        .ChildrenFactory(_ => Array.Empty<TestNode>())
        .Services(hub, dispatcher)
        .VmFactory(ctx => new TestNode(
            ctx.Model, ctx.ChildrenFactory, ctx.Hub, ctx.Dispatcher,
            ctx.Name, ctx.Hint, ctx.EagerChildren))
        .Build();
    ```

=== "Python"

    ```python
    root = (
        HierarchicalVMBuilder[str, HierarchicalVM[str, Any]]()
        .model("root")
        .children_factory(lambda _parent: [])
        .services(hub, dispatcher)
        .vm_factory(HierarchicalVM)
        .build()
    )
    ```

=== "TypeScript"

    ```ts
    const root = new HierarchicalVMBuilder<string, TestNode>()
      .model("root")
      .childrenFactory((_parent) => [])
      .services(hub, dispatcher)
      .vmFactory((ctx) => new TestNode(ctx))
      .build();
    ```

=== "Swift"

    ```swift
    let root = try HierarchicalVM<String, TestNode>.builder()
        .model("root")
        .childrenFactory { _ in [] }
        .services(hub: hub, dispatcher: dispatcher)
        .vmFactory { model, childrenFactory, hub, dispatcher, name, hint, eager in
            TestNode(
                model: model,
                childrenFactory: childrenFactory,
                hub: hub,
                dispatcher: dispatcher,
                name: name,
                hint: hint,
                eagerChildren: eager
            )
        }
        .build()
    ```

That split is the practical rule: use the tree primitive when the tree is real,
not simply because the UI displays indentation.

## 6.2.7.9. Common Pitfalls

- Recursing `CompositeVM` instead of using the tree primitive and then having to
  rebuild `Parent`, `Depth`, and `Path` yourself.
- Expecting lazy children to exist during construct without materializing them.
- Expecting `dispose()` on a node to dispose its children. Dispose the subtree
  explicitly (§6.2.7.4).
- Treating cache invalidation as structural mutation. It is a refresh contract,
  not an add/remove event.
- Reparenting a node under itself or its descendants. The contract rejects these
  cycles.
- Using a mutable or call-dependent batch key selector. Parked nodes are retried
  with the next call's selectors, so key semantics must stay stable.
- Calling the inherited `select()` of a node that no container holds. It does
  nothing; use `TreeSelection` (§6.2.7.6).
- Treating `park` as a general retry queue. Only missing-parent items park;
  duplicates, cycles, and invalid links are terminal results.

## 6.2.7.10. Related Primitives

- Alternatives: [Composite Family](composite-family.md) when the children form
  one flat list.
- [Composite Family](composite-family.md)
- [State & Reactive Helpers](../state-reactive-helpers.md)
- [Builders, Collections & Tree Utilities](../builders-collections-tree-utilities.md)
