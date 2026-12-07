# ADR 0297 — Rust wrapper nodes delegate with a macro

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (decision record; no chapter changes)
- **Related:** ADR-0205, #1955, #67, #399, #400, #1606.

## 1. Context

A Rust application view-model that adds its own members wraps a built-in VMx view-model and
implements `VmNode` by hand. `VmNode` has 16 methods, and its rustdoc asks wrappers to forward five
defaulted ones, four of them hidden. The notes-showcase example forwarded 11 and omitted those five,
so its nodes fell back to the hub (ADR-0205) and dropped background hook failures.

## 2. Decision

`vmx::delegate_vm_node!(Wrapper => field)` implements `PartialEq` and `Eq` by node id and forwards
all 16 `VmNode` methods to one field that implements `VmNode`. A second form takes generics:
`delegate_vm_node!({ M: Bounds } Wrapper<M> => field)`. `VmNode` does not change, so `set_parent_id`
stays required. A wrapper's extra cleanup and child lifecycle go through the existing component hooks
(`own`, `on_construct_children`, `on_destruct_children`), so the macro takes no hooks.

## 3. Consequences

- Rust only; the other flavors use inheritance and need no forwarding. No public API break: a
  declarative macro over `std` only, with no new dependency.
- A guard test reads the `VmNode` trait and fails when a method is missing from the macro.
- Rejected: a blanket-impl delegation trait (it conflicts with every existing `VmNode` impl); a
  derive macro (a second crate plus `syn` and `quote`); a reduced trait with a hidden core accessor
  (`ComponentCore` is `pub(crate)`); making `set_parent_id` optional (it would break hand-written impls
  for no user gain).
