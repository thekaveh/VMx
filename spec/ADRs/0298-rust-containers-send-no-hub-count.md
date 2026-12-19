# ADR 0298 — Rust containers send no hub `Count` message

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 01 §1.4; chapter 12 `COMP-049` note)
- **Amends:** [ADR-0142](0142-vm-collections-publish-collection-changes-on-the-hub.md) §3 and [ADR-0190](0190-disposed-tree-nodes-refuse-structural-calls.md) §2.2 rule 1. Related: [ADR-0085](0085-shared-vm-collection-move.md), [ADR-0208](0208-rust-collection-local-events-and-paging-notifications.md) §2.2, #2505, #2498.

## 1. Context

For each membership change, a Rust `CompositeVm` or `GroupVm` sent two hub messages: a `CollectionChangedMessage` and a `PropertyChanged("Count")`. The C#, Python, TypeScript and Swift containers send one. Every hub subscriber runs once per message, so the extra message doubled the hub work of each membership change. vmx-rs 0.37.0 is the first crates.io release and is still unreleased, so no published behaviour changes.

## 2. Decision

1. A Rust `CompositeVm` or `GroupVm` sends exactly one hub message per effective change: its `CollectionChangedMessage`.
1. Its local `Count` notification is unchanged.
1. ADR-0208 §2.2 item 5 describes lists made with the public `with_hub`, which keep both hub messages.
1. ADR-0142 §3's Rust `Count` sentence and ADR-0190 §2.2's "Rust's `Count` message follows the same rule" no longer apply, because there is no such message.

## 3. Consequences

- Rust code that listened for a container's hub `Count` reads `len()` after each `CollectionChanged`.
- No public signature changes.

## 4. Rejected alternatives

- Keep the message: it leaves a Rust-only hub message that no divergence record (ADR-0009) lists.
- Drop it for every Rust list: it also changes the public `ObservableList::with_hub` contract (ADR-0208 §2.2 item 5, COL-023 tests) with no consumer asking for it.
