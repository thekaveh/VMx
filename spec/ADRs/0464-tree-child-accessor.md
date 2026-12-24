# ADR 0464 — The tree walks' child rule is a public accessor

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 13 §2.1; `UTIL-007`)
- **Related:** [ADR-0050](0050-v3-parent-member-messaging-and-selection-clarifications.md),
  [ADR-0170](0170-tree-walks-report-invalid-factory-output.md),
  [ADR-0207](0207-rust-filtered-views-and-heterogeneous-tree-walks.md),
  [ADR-0212](0212-batch-attachment-indexes-attached-subtrees.md),
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md),
  [ADR-0402](0402-tree-children-hook-per-flavor.md), #1653, #1612, #669.

## 1. Context

`walk`, `walk_expanded` and `find` share one rule for the children of a node (chapter 13 §2,
ADR-0402). C#, Python, TypeScript and Swift kept that rule in a private function. Only Rust
had a public one.

A tool that draws the tree or builds a parent map needs the children of one node, so it copied
the rule. The copies were wrong. The Python inspector example read `__iter__` only, so it
showed no aggregate slots, and it caught `TypeError`, which chapter 13 §6.1 forbids for the
walks.

## 2. Decision

### 2.1 One public accessor in each flavor

| Flavor     | Accessor                          | Result                        |
| ---------- | --------------------------------- | ----------------------------- |
| C#         | `Tree.ChildrenOf(node)`           | `IEnumerable<IComponentVM>`   |
| Python     | `children_of(node)`               | `Iterator[ComponentVMProto]`  |
| TypeScript | `childrenOf(node)`                | `Iterable<ComponentVMBase>`   |
| Swift      | `childrenOf(_:)`                  | `throws -> [ComponentVMBase]` |
| Rust       | `TreeNodeRef::try_children_nodes` | `VmxResult<Vec<TreeNodeRef>>` |

The walks call the accessor, so each flavor holds one copy of the rule. Chapter 13 §2.1 states
the contract, and `UTIL-007` checks that `walk` is the closure of the accessor.

### 2.2 Rules

1. **The rule is that of the walks.** It covers containers, `HierarchicalVM`, aggregate slots
   and the tree-children hook of ADR-0402. A later change to the rule changes the accessor too.
1. **Registered members.** The Swift and Rust walks already visit the members of a node after
   its children (ADR-0236 §2.4). Their accessors list these members in the same place. Members
   are not public yet. #2142, #2143 and #2144 add them to the walks of TypeScript, C# and
   Python, and #669 adds them to chapter 13.
1. **Rust.** Both Rust methods existed. `TreeNode::try_children_nodes` is the hook that a type
   implements, and it lists no members. `TreeNodeRef::try_children_nodes` is what the walks read
   for every node. The member step was in a private function of the walks and is now in
   `TreeNodeRef::try_children_nodes`. No signature and no public result changes.
1. **Expansion.** The accessor lists the children of a collapsed node. A tree view needs them
   to know that the node can expand. `walk_expanded` keeps its own check.
1. **Errors.** A failing read reaches the caller (chapter 13 §6.1). The lazy flavors report it
   when the sequence is read, not at the call.
1. **Changes during a read.** A caller copies the listing before it changes the children of the
   node. Swift and Rust return an array, which is a copy. The other flavors read what the node
   iterates. For a composite or a group, C# and Python iterate a copy, and TypeScript iterates
   the live list, so a loop that removes each child skips every second one. A `HierarchicalVM`
   iterates its live list: the loop skips in Python and TypeScript, and C# throws
   `InvalidOperationException`. The walks behave in the same way, and this decision does not
   change that.

### 2.3 Names

`ChildrenOf` was the private C# name. No public name of a flavor collides with the new names.
Swift uses `childrenOf(_:)` and not `children(of:)`, because inside a `HierarchicalVM` subclass
the `children` member can hide a global function `children`.

## 3. Consequences

- The change is additive. Walk order, `UTIL-001` to `UTIL-006` and `EXP-005` stay.
- The inspector uses the accessor. It now shows aggregate slots and no longer hides an error.
- The activation of registered reactive state keeps its own child read. It skips children that
  are not materialized and reads no tree-children hook, so it is a different rule.

## 4. Rejected alternatives

- **A public `Parent` member.** ADR-0050 keeps it internal. A parent map built from the
  accessor is enough.
- **A `children` property on every view-model.** It clashes with the `children` members that
  containers already have.
- **Waiting for #669.** The accessor exposes the rule as it is, and members join it when #669
  lands.
- **A new Rust function `children_of`.** It would be a second name for an existing method.
