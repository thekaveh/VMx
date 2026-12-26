# 13 — Tree utilities

VMx instances form a tree rooted at any `IComponentVM`, with the children that
§2 defines. Three helpers walk that tree without requiring knowledge of any
specific container type, and `children_of` lists the children they read.

This module shipped in spec v1.1.

## 1. Members

```
walk(root: IComponentVM) -> Iterable<IComponentVM>
find(root: IComponentVM, predicate: (IComponentVM) -> bool) -> IComponentVM?
walk_expanded(root: IComponentVM) -> Iterable<IComponentVM>      # spec v2.0
children_of(node: IComponentVM) -> Iterable<IComponentVM>        # spec v3.30
```

## 2. `walk`

Yields `root` first, then every descendant in depth-first **pre-order**:

```
walk(root) =
    yield root
    for child in children(root): walk(child)

children(node) =
    if node is HierarchicalVM:          node.children                  (§6)
    elif node is CompositeVM or GroupVM: node.children
    elif node is AggregateVMN:           non-null slots, Component1, Component2, … order
    elif node has a tree-children hook:  the view-models the hook yields, in its order
    else:                                none
```

A view-model that is not a container or `HierarchicalVM` contributes children
only through its flavor's tree-children hook: C# `IEnumerable<IComponentVM>`;
Python `__iter__`; TypeScript `[Symbol.iterator]`; Swift
`TreeChildrenProviding`; Rust `TreeNode::try_children_nodes` (ADR-0402).
Python and TypeScript skip items that are not view-models. A view-model
without a hook is a leaf and yields exactly itself. The aggregate slot accessor
(`components()`) is not a hook (ADR-0009 §2.47 records a TypeScript 3.x
exception). An error raised while a hook yields children propagates to the
caller (ADR-0212).

Properties:

- The iteration is lazy in C#, Python, and TypeScript; §4 gives the Swift and
  Rust return shapes. Consumers MAY stop iterating early.
- The order is deterministic given a stable children sequence. For
  `AggregateVMN`, slots are visited in `Component1, Component2, …` order;
  empty slots (`null` / `None`) are skipped.
- `walk` keeps no visited set. A node that two paths reach, such as a tree
  node that a composite also holds (chapter 18 §10), is yielded once per path,
  in pre-order; `find` returns the first match in that order (ADR-0401).

`walk` does NOT trigger any lifecycle transition; it is a pure read.

### 2.1 `children_of`

`children_of(node)` is the public form of the `children` rule. It lists the
children that `walk` descends into below `node`, in walk order: the children of
a container or `HierarchicalVM`, an aggregate's non-empty slots in slot order,
the view-models that a tree-children hook yields, and nothing for a leaf.
`walk`, `walk_expanded`, and `find` read children only through it, so
`walk(root)` is `root` followed by the `walk` of each entry of
`children_of(root)` (ADR-0464).

Properties:

- It reads one level and triggers no lifecycle transition.
- It ignores `IExpandable`: a collapsed node lists its children. Only
  `walk_expanded` stops there (§5).
- A failing children read propagates as §6.1 states.
- The order is deterministic given a stable children sequence. A caller that
  changes the children of `node` copies the listing first.

C# `Tree.ChildrenOf(node)`, Python `children_of(node)` and TypeScript
`childrenOf(node)` return the same lazy sequence type as `walk`, and a failing
read surfaces when the caller reads the sequence. Swift `childrenOf(_:)` is
`throws -> [ComponentVMBase]`. Rust `TreeNodeRef::try_children_nodes` returns
`VmxResult<Vec<TreeNodeRef>>`; `TreeNodeRef::new(node)` wraps a node for it, as
the walks do.

## 3. `find`

Returns the first node for which `predicate(node)` is truthy when iterating in
`walk` order, or `null` / `None` if no node matches.

Properties:

- `find(root, _ => true)` returns `root`.
- `find` SHOULD short-circuit on the first match (no traversal of the remaining
  tree).
- The predicate is invoked at most once per visited node.

## 4. Idiomatic surface

| Flavor     | Module          | Walk / WalkExpanded return                   | Find return                      |
| ---------- | --------------- | -------------------------------------------- | -------------------------------- |
| C#         | `VMx.Tree`      | `IEnumerable<IComponentVM>` (lazy)           | `IComponentVM?`                  |
| Python     | `vmx.tree`      | `Iterator[ComponentVMProto]` (generator)     | `ComponentVMProto \| None`       |
| TypeScript | `@thekaveh/vmx` | `Iterable<ComponentVMBase>` (generator)      | `ComponentVMBase \| null`        |
| Swift      | `VMx`           | `throws -> [ComponentVMBase]` (materialized) | `throws -> ComponentVMBase?`     |
| Rust       | `vmx`           | `VmxResult<Vec<TreeNodeRef>>` (materialized) | `VmxResult<Option<TreeNodeRef>>` |

Rust walks any `TreeNode` root. `TreeNode::try_children_nodes` lists a node's
children as type-erased `TreeNodeRef` handles, so a walk crosses containers
whose children have different types. `CompositeVm`, `ModeledCompositeVm`, and
`GroupVm` list their children, `AggregateVm1` to `AggregateVm6` list their
present components in slot order, `HierarchicalVm` lists its children, and
`ForwardingCompositeVm` lists the children of the composite it wraps (ADR-0395).
`TreeNodeRef::downcast` returns the concrete node (ADR-0207).

`walk_expanded` (spec v2.0) shares the same return shape as `walk` per flavor.
Swift returns materialized `[ComponentVMBase]` arrays rather than lazy sequences
(idiomatic per ADR-0059 §2.5; `find` still short-circuits, and the result is
identical for the finite trees this API supports).

## 5. Expand-aware traversal (spec v2.0)

`walk_expanded` is a variant of `walk` that only descends into children whose
parent reports as expanded (per ADR-0015 and the `IExpandable` capability
in `14-capabilities.md`):

```
walk_expanded(root) =
    yield root
    if root is IExpandable AND root.IsExpanded == false:
        return                  # do not descend
    for child in children(root): walk_expanded(child)   # §2
```

Properties:

- `walk_expanded` reads children with the §2 `children` rule, gated only by
  the `IExpandable` check.
- A node that does NOT implement `IExpandable` is treated as always-expanded
  (i.e., the traversal descends as `walk` would).
- "Implements `IExpandable`" is the flavor's capability test (chapter 14 §4). In
  TypeScript a node implements it only after it calls
  `declareCapabilities(this, "IExpandable")`, so a node that exposes `isExpanded`
  without the declaration is walked as always-expanded.
- A node that DOES implement `IExpandable` gates descent on `IsExpanded`:
  collapsed nodes contribute themselves to the iteration but contribute none
  of their descendants.
- Like `walk`, the iteration is deterministic and triggers no lifecycle
  transitions.

This helper enables tree-view consumers to render only the visible portion
of the VM tree without writing their own descent logic.

## 6. Integration with `HierarchicalVM`

When applied to a `HierarchicalVM<TModel, TVM>` instance:

- `walk(node)` yields depth-first descendants including the root. Order is
  `parent → children[0] → children[0].children[0] → … → children[1] → …`.
- `walk_expanded(node)` honors the lazy boundary: an `ExpandableState`-composed
  node whose `IsExpanded == false` does NOT yield its children. Useful for
  tree-view rendering that should only show expanded branches.

Rust composes the state with `HierarchicalVm::compose_expansion`, and
`TreeNode::expandable` then returns it (ADR-0207).

See [chapter 18](18-hierarchical-vm.md) for HierarchicalVM details.

### 6.1 Invalid factory output

A walk can reach a node whose lazy children factory returns invalid output
(chapter 18 §4). Then `walk`, `walk_expanded`, and `find` report the
hydration error to the caller as the flavor's ordinary recoverable error. They
never stop the process (ADR-0170):

| Flavor     | Failure surface                                                                                                            |
| ---------- | -------------------------------------------------------------------------------------------------------------------------- |
| C#         | The `Children` error (`InvalidOperationException`) propagates when the lazy sequence reaches the node.                     |
| Python     | The `children` error (`ValueError`; `TypeError` for a non-iterable result) propagates when the generator reaches the node. |
| TypeScript | The `children` error (`Error`) propagates when the generator reaches the node.                                             |
| Swift      | `walk`, `walkExpanded`, and `find` throw `HierarchyError.invalidFactoryOutput`.                                            |
| Rust       | `walk`, `walk_expanded`, and `find` return the `try_children` error (`VmxError::InvalidArgument`).                         |

Swift and Rust read the fallible `tryChildren()` / `try_children()` accessor
for this. Rust reads it through `TreeNode::try_children_nodes`, which returns
no children by default. The rejected node keeps no children cache, so a later
walk runs the factory again. A walk reads a node's children only when it
descends into that node. `find` therefore returns a match that it reaches
before the failing node, and `walk_expanded` never reads the children of a
collapsed node.

No walk catches an error from a children read. Python reads children through
`iter(node)`. A `TypeError` from `iter(node)` propagates, as in C# and
TypeScript, and a node whose `iter()` fails is never walked through its
`components()` slots instead (ADR-0212). `UTIL-004` pins the failure rule.

## 7. Conformance

Chapter 12 §14 holds the `UTIL` IDs, and §22 holds the `EXP` IDs. The table
maps each ID to the rules of this chapter, and chapter 12 states the behavior
of each ID.

| IDs                                | Rules                                              |
| ---------------------------------- | -------------------------------------------------- |
| `UTIL-001`, `UTIL-002`, `UTIL-005` | §2 `walk`                                          |
| `UTIL-006`                         | §2 tree-children hook                              |
| `UTIL-007`                         | §2.1 child accessor                                |
| `UTIL-003`                         | §3 `find`                                          |
| `UTIL-004`                         | §6.1 invalid factory output                        |
| `EXP-005`                          | §5 expand-aware traversal                          |
| `EXP-001`..`EXP-004`               | chapter 05 §8 `ExpandableState`, which §5 composes |
