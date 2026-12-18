# ADR 0402 — Tree walks read a non-container view-model's children through one per-flavor hook

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (chapter 13 §2, §5 and §7; `UTIL-006`)
- **Related:** [ADR-0058](0058-v3-hold-explicit-aggregate-arity-surface.md),
  [ADR-0207](0207-rust-filtered-views-and-heterogeneous-tree-walks.md),
  [ADR-0212](0212-batch-attachment-indexes-attached-subtrees.md),
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md),
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md) §2.47, #669, #1653,
  #1612, #2788.

## 1. Context

Chapter 13 §2 descended into three container kinds, `CompositeVM`, `GroupVM`
and `AggregateVM1` to `AggregateVM6`, and said that a leaf yields only itself.
Chapter 13 §6 also walks `HierarchicalVM`. The flavors also descend into
view-models that are none of these, each by a different route, and Swift by
none:

| Flavor     | A non-container view-model contributes children when it          |
| ---------- | ---------------------------------------------------------------- |
| C#         | implements `IEnumerable<IComponentVM>`                           |
| Python     | defines `__iter__`, or any `components()` method                 |
| TypeScript | defines `[Symbol.iterator]`, or any `components()` function      |
| Swift      | cannot: the walks read only the internal `_TreeContainer`        |
| Rust       | implements `TreeNode::try_children_nodes` (default: no children) |

The same class was therefore a container in Python and TypeScript and a leaf
in Swift, and a Swift consumer had no way to opt in.

`components()` is the aggregate slot accessor (VMX-023, VMX-137, ADR-0058). It
is not documented as a hook: no page under `docs/content` names it, and
ADR-0236 §4 rejects walk lists kept by hand in `components()`. One private
TypeScript consumer is known to add `components()` to view-models that are not
containers. No public consumer does: aws-tui and the examples define none.

Chapter 13 also had text defects. Its introduction said "Two helpers" where §1
lists three. The §5 pseudocode repeated the §2 type tests, and neither named
`HierarchicalVM`. The Swift and Rust materialization note appeared in §2, §4
and §5. §5 kept history in a normative property: "An earlier revision of this
pseudocode wrote '`if root has children`', which read as composites/groups only;
the aggregate-slot descent the implementations have always performed is now
explicit (clarified in v3 via ADR-0051)." That history now lives here.

## 2. Decision

### 2.1 One child rule

A view-model that is not a container or `HierarchicalVM` contributes children
only through its flavor's tree-children hook:

| Flavor     | Tree-children hook                                    |
| ---------- | ----------------------------------------------------- |
| C#         | `IEnumerable<IComponentVM>`                           |
| Python     | `__iter__`                                            |
| TypeScript | `[Symbol.iterator]`                                   |
| Swift      | `TreeChildrenProviding`, a new public protocol (§2.3) |
| Rust       | `TreeNode::try_children_nodes` (default: no children) |

The walks visit the view-models the hook yields, in its order. Python and
TypeScript skip items that are not view-models. A view-model without a hook is
a leaf and yields exactly itself. An error raised while a hook yields children
propagates to the caller, as ADR-0212 requires for every children read.

Chapter 13 §2 states this as one `children` rule that `walk`, `find` and
`walk_expanded` share: `HierarchicalVM` children, then `CompositeVM` or
`GroupVM` children, then the non-null aggregate slots, then the hook, and
otherwise none. §5 reads children with the same rule, gated only by the
`IExpandable` check. `UTIL-006` pins the rule in all five flavors.

### 2.2 `components()` is not a hook

`components()` is the aggregate slot accessor, read only from VMx aggregates.

- **Python** stops reading `components()` from other classes in this change.
  Its next release is already a major version (ADR-0231), so the source break
  ships there with a `**BREAKING:**` CHANGELOG entry.
- **TypeScript** keeps the route in 3.x and deprecates it. TypeScript 4.0 reads
  `components()` only from VMx aggregates (ADR-0009 §2.47, #2788).
- **C#, Swift and Rust** never read `components()` from a view-model that is
  not an aggregate, so nothing changes there.

### 2.3 Swift `TreeChildrenProviding`

Swift gains a public protocol:

```swift
public protocol TreeChildrenProviding: AnyObject {
    var treeChildren: [ComponentVMBase] { get throws }
}
```

`walk`, `walkExpanded` and `find` read a node's children from the internal
`_TreeContainer` conformance of a VMx container, else from
`TreeChildrenProviding`, else the node is a leaf. `_TreeContainer` stays
internal. A thrown error propagates from the walk. The walks keep their
explicit stacks.

### 2.4 Members come after the hook

#669 makes members public (ADR-0236) and adds the member step after the hook
step: a walk visits a view-model's members after the children that the
container rule or the hook yields, and a member that the hook already yielded
is not visited twice (ADR-0236 §2.4). The second of #669 and this change to
land takes the next free `UTIL` ID and merges the §2 pseudocode.

## 3. Why

- Four flavors already honor their iteration contract. Choosing it changes no
  C#, Rust or TypeScript code and adds one Swift protocol.
- The other answer, only containers, `HierarchicalVM` and members, would need
  a sealed marker in C#, Python and TypeScript and break the
  `IEnumerable<IComponentVM>`, `__iter__` and `[Symbol.iterator]` routes, which
  consumers implement for their own reasons, while members are not public yet.
- `components()` is undocumented as a hook, and ADR-0236 §4 rejects hand-kept
  `components()` lists for walks.
- Removing a released route is a source break. Python's next release is
  already a major; TypeScript's waits for 4.0, as ADR-0009 §2.37 does for
  #1888.

## 4. Consequences

- Chapter 13 §2 has one child rule, and §5 reuses it. The introduction names
  three helpers, §5 drops the history sentence, and the Swift and Rust return
  shapes are stated only in §4.
- `UTIL-006` joins chapter 12 §14, with one passing test in each flavor.
- Swift adds `TreeChildrenProviding`, an additive public API change.
- Python `walk`, `walk_expanded` and `find` read `components()` only from
  `_AggregateVMBase` subclasses. A Python view-model that listed its children
  in `components()` must define `__iter__` instead. The `UTIL-002` test of an
  arity-7 aggregate now subclasses `_AggregateVMBase`.
- TypeScript deprecates the `components()` route for view-models that are not
  aggregates and removes it in 4.0 (ADR-0009 §2.47, #2788).
- C# and Rust code does not change.
- Walk order, `UTIL-001` to `UTIL-005`, `HierarchicalVM` descent (chapter 13
  §6) and the ADR-0212 error rule do not change.

## 5. Rejected alternatives

- **Only containers, `HierarchicalVM` and members contribute children.** It
  breaks three public iteration routes and leaves no opt-in for composed
  view-models.
- **Keep `components()` as a second hook in Python and TypeScript.** C# and
  Swift would need a reflected or second protocol, and the divergence stays.
- **Remove the TypeScript route in 3.x.** A source break under a minor version
  (README §6.1).
