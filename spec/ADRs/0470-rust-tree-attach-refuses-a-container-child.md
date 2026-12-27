# ADR 0470 — A Rust tree attach refuses a node that a container holds

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 18 §10; Rust only)
- **Extends:** [ADR-0401](0401-tree-node-as-container-child.md) §2.3. Related:
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md) §2.46,
  [ADR-0107](0107-atomic-container-ownership-transfer.md), #1960, #2981.

## 1. Context

In Rust a node has one parent link: a container handle or a tree parent id. ADR-0401 §2.3
records that `CompositeVm::add` refuses a node that has a tree parent. It says nothing about the
opposite order, and Rust accepted it: `add_child` and `reparent_child` returned `Ok`, a children
factory could return the node, and the attach replaced the container handle. The container still
listed the node, but `can_select()` was false and `select()` did nothing.

`attach_many` lost the handle in a second way. After a refused attach, its rollback cleared the
parent link of the candidate without a check that the attach had set it.

## 2. Decision

1. Rust refuses both orders. `add_child` and `reparent_child` return
   `Err(VmxError::InconsistentParent)` for a node that a live container holds. A children factory
   that returns such a node fails with `VmxError::InvalidArgument`. `attach_many` rejects it with
   `AttachmentFailed`. The node keeps its container, and the tree does not change.
1. A node is free again when its container removes, replaces or clears it, or is dropped.
1. The rollback of `attach_many` detaches a candidate only from the parent of that attach.

## 3. Consequences

- A call that returned `Ok` and lost the container link now returns an error. No Rust signature
  changes.
- C#, Python, TypeScript and Swift keep both links (ADR-0401 §2.1). ADR-0009 §2.46 records the
  difference for both orders.
- The Rust tests of `HIER-052` assert the refusals. `HIER-052` itself does not change.

## 4. Rejected alternative

- **Keep both links in Rust.** It needs a redesign of the parent fields of the component core and
  of the parent transfer, which the owner declined for now (#1960).
