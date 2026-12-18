# ADR 0400 — Rust lifecycle capability traits return the transition result

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 14 §2.3 and chapter 02 §2.1, Rust only; no spec text changes)
- **Related:** [ADR-0203](0203-rust-lifecycle-errors-hook-methods-and-stored-walks.md),
  [ADR-0206](0206-rust-public-surface-parity.md), #1840, #1284, #1920.

## 1. Context

Chapter 02 §2.1 requires every illegal Rust lifecycle call to return `VmxError::InvalidLifecycleTransition`, and
chapter 14 §2.3 says the lifecycle capabilities mirror chapter 02. The Rust `Constructable::construct`,
`Destructable::destruct` and `Reconstructable::reconstruct` returned `()`. Their blanket implementations for every
`VmNode` discarded the `VmxResult` of the node call, and the blanket `reconstruct` returned silently outside
`Constructed`. Generic code bound on these traits could not see a refused transition or a hook failure. The C#,
Python, TypeScript and Swift capabilities raise; Swift declares the protocol methods `throws`.

The inherent `reconstruct()` methods already return the destruct error and a synchronous construct error. When a
background destruct settles later, the inherent container `reconstruct()` constructs in a settle callback and sends
the construct error to `background_errors()` (`ComponentCore::construct_after_destruct`).
[ADR-0263](0263-reconstruct-failure-reaches-the-caller.md) §2.2 keeps the Rust deferred construct error on that
stream.

`vmx-rs` has no `rust-v*` tag, so 0.37.0 is unreleased. ADR-0206 accepted breaking Rust signature changes on the
same ground.

## 2. Decision

Readiness revision of #1840, 2026-12-03; the owner confirms or changes it when reviewing this ADR.

1. `Constructable::construct`, `Destructable::destruct` and `Reconstructable::reconstruct` return `VmxResult<()>`.
   The blanket implementations return the `VmNode` result.
1. The blanket `reconstruct` returns
   `Err(VmxError::InvalidLifecycleTransition { from: <status>, operation: "reconstruct" })` when
   `can_reconstruct()` is false, returns the destruct error, and returns the construct error when the destruct
   settled at once.
1. When a background destruct settles later, `reconstruct` returns `Ok(())`. The construct runs in the settle
   callback, and its error goes to `VmNode::background_failure_stream()`, the stream behind the type's
   `background_errors()`, as the inherent container `reconstruct()` does. A node that does not override that method
   (default `None`) still drops the error, as its rustdoc states.

## 3. Consequences

- A source break in the unreleased 0.37.0. A custom implementation of these traits must return `Ok(())` or the
  error, and a call through a trait, such as `Destructable::destruct(&node);`, now returns a `#[must_use]` result.
  The Rust CHANGELOG records the break.
- The API baseline stays at 0.37.0. If `cargo semver-checks` reports the break, the next pull request moves
  `langs/rust/api/baseline-revision` to the `develop` commit that merged this change, as #2710 did
  (CONTRIBUTING.md §2.8).
- No spec text and no conformance ID change: the other four flavors already raise. The Rust tests
  `lifecycle_capabilities_return_the_transition_result`, `reconstructable_trait_refuses_outside_constructed` and
  `reconstructable_trait_sends_a_deferred_construct_error_to_background_errors` pin the three rules.
- The Rust parity ledger records the item as resolved (§12.19).

## 4. Rejected alternatives

- Keep `()` and document the difference in ADR-0009: leaves a gap that chapter 02 §2.1 forbids, for no
  compatibility gain before the first release.
- Add `VmNode::reconstruct` with a default body: grows the node trait that every VM type implements, while the
  blanket implementation already reaches everything it needs.
