# ADR 0496 — A VM-container index replacement is a Remove, then an Add, in every flavor

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 06 §4; chapter 01 §1.4; chapter 07 §1; `COMP-070`)
- **Related:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md),
  [ADR-0085](0085-shared-vm-collection-move.md),
  [ADR-0142](0142-vm-collections-publish-collection-changes-on-the-hub.md), #1770.

## 1. Context

A composite or a group can get a new child at an existing index. Chapter 06 §4 gave no
collection-change rule for that operation. Chapter 01 §1.4 and `COMP-042` said only that each
flavor keeps its local form, and no test checked the order or the indices.

C#, Python, TypeScript and Swift raise `Remove` for the old child, then `Add` for the new child,
at the same index. Rust published one `Replace` with equal old and new indices. No platform
reason exists for the difference, because the Rust stream also carries `Remove` and `Add`.

## 2. Decision

1. In every flavor, an index replacement in a `CompositeVM` or a `GroupVM` raises `Remove` with
   the old index, then `Add` with the same new index. Each local event is followed by its hub
   message.
1. Rust `CompositeVm::replace` and `GroupVm::replace` publish that pair.
1. The serviced collections of chapter 21 §2.3.2 keep one `Replace`.
1. `COMP-070` checks the rule for a composite and a group.

## 3. Consequences

- A Rust subscriber of a container receives two events for a replacement, not one `Replace`. The
  first release of `vmx-rs` on crates.io contains this change.
- No public API changes.

## 4. Rejected alternatives

- **Keep the Rust `Replace`, with an entry in ADR-0009.** A consumer would handle two forms for
  one operation.
- **One `Replace` in all five flavors.** That changes released behavior in four packages, and
  adds a value to the TypeScript action type.
