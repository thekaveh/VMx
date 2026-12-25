# ADR 0401 — A tree node can also be a container child

- **Status:** Accepted (§2.3 extended by ADR-0470)
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 18 §10, chapter 13 §2; `HIER-052`, `UTIL-005`)
- **Clarifies:** [ADR-0164](0164-tree-selection-helper.md) §1. Related:
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md),
  [ADR-0105](0105-atomic-hierarchy-attachment.md),
  [ADR-0107](0107-atomic-container-ownership-transfer.md), #1960, #1967.

## 1. Context

Chapter 18 §10 said that a tree node cannot be the `Current` item of a
container, because its inherited `Select()` reads the container back-reference
(chapter 05 §6.1) and tree nodes never set it. The hierarchical family docs
page and the `TreeSelection` doc comments of Python, TypeScript, Swift and Rust
repeated the sentence. ADR-0164 §1 states the same premise.

The sentence holds only for a node that no container holds. Tree attachment
does not set the container back-reference, but a container does. In C#,
Python, TypeScript and Swift a `CompositeVM` accepts a `HierarchicalVM` node
that has a tree parent, and the node can then be the composite's `Current`.
The readiness revision of #1960 ran this scenario in Python: a tree `root` has
the child `n`, a constructed composite `favorites` adds `n`, `n.construct()`
and `n.select()` run, and a composite `app` holds `[root, favorites]`.

```text
can_select before add: False
can_select after add: True
fav.current is n: True n.is_current: True
ts.current is n: True n.parent is root: True
walk names: ['app', 'root', 'n', 'favorites', 'n']
after fav.dispose: n.status ConstructionStatus.DISPOSED n in root.children True
```

Rust refuses the add. `CompositeVm::add` returns
`Err(VmxError::InconsistentParent)` for a node that has a tree parent and no
container handle (`begin_parent_transfer` in `langs/rust/src/tree.rs`).

No test pinned what selection, removal, disposal and `walk` do in this case,
and chapter 13 §2 said nothing about a node that two paths reach.

## 2. Decision

### 2.1 A tree node may also have one container

A tree node MAY also be the child of one `CompositeVM` or `GroupVM`. That
container is its only owner (ADR-0107), and its ownership and selection rules
apply: the node can be the composite's `Current`, and `IsCurrent` reads that
composite.

The tree link stays non-owning (ADR-0105, chapter 18 §3). Removing the node
from the container, or disposing the container, does not detach it from its
tree parent. Disposing the container disposes the node, as it disposes any
child, and the node stays in its tree parent's child list.

A node that only a tree holds has no container, so its inherited `CanSelect()`
is false and `Select()` does nothing. ADR-0164 §1's "Tree nodes never set that
reference" holds for such a node. A consumer that needs one current node per
tree still composes `TreeSelection` on the root.

`HIER-052` pins this rule.

### 2.2 `walk` yields a node once per path

`walk` keeps no visited set. A node that two paths reach, such as a tree node
that a composite also holds, is yielded once per path, in pre-order. `find`
returns the first match in that order. All five flavors walk this way today.

`UTIL-005` pins this rule.

### 2.3 Rust refuses the add

Rust keeps its refusal. `CompositeVm::add` of a node that has a tree parent
returns `Err(VmxError::InconsistentParent)`, and the node keeps its tree
parent. The owner chose to record the difference (#1960, 2026-12-13) rather
than change the Rust parent transfer first. ADR-0009 §2.46 records it, and the
Rust tests of `HIER-052` and `UTIL-005` assert the refusal. A later Rust issue
can remove the difference.

## 3. Consequences

- No library code changes. Chapter 18 §10, chapter 13 §2, the docs page and
  the four doc comments now describe the behavior that the flavors have.
- Two conformance IDs: `HIER-052` (chapter 12 §25) and `UTIL-005`
  (chapter 12 §14). Each flavor has one passing test per ID.
- ADR-0164 §1's premise that tree nodes never set the container
  back-reference holds only for a node that no container holds. ADR-0164's
  `TreeSelection` rules (chapter 18 §10.1 to §10.4) do not change.
- The one-owner rule of #1967 holds: the container is the owner, and the tree
  link is the non-owning link.
- Rust differs: it refuses the add with `InconsistentParent` (ADR-0009 §2.46).

## 4. Rejected alternatives

- **Refuse a tree node as a container child in every flavor.** A source and
  behavior break, new checks on five container add paths and five tree attach
  paths, and a release decision, with no evidence of harm beyond the false
  docs.
- **Yield each node once in `walk`.** A visited set in five flavors would add
  an allocation to every walk for a shape that this ADR documents, not
  encourages.
- **Leave the spec silent.** The docs would keep telling consumers that a
  configuration that works cannot exist.
- **Change Rust first.** It needs a Rust library change to the parent
  transfer and a prerequisite issue before the false text is corrected.
