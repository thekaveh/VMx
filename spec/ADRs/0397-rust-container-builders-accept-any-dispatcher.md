# ADR 0397 — Rust container builders accept any Dispatcher in services

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 10 §3). The spec version does not move.
- **Amends:** [ADR-0206](0206-rust-public-surface-parity.md) §1 item 6. Related:
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md), #1268, #1602.

## 1. Context

ADR-0206 §1 item 6 says that the other Rust builders accept any `Dispatcher`,
and ADR-0009 repeats the statement. Before this change, only
`ComponentVmBuilder`, `ReadonlyComponentVmBuilder`, `ModeledCompositeVmBuilder`
and `HierarchicalVmBuilder` did.

`CompositeVmBuilder`, `GroupVmBuilder` and `AggregateVm1Builder` to
`AggregateVm6Builder` had `services(self, hub, dispatcher: D) -> Self`, where
`D` is the builder's own type parameter. Their `builder()` constructors return
the `NullDispatcher` form, so a caller that passed a `ManualDispatcher` got a
type error. Chapter 10 §3 requires `Services(IMessageHub, IDispatcher)` for
these containers.

## 2. Decision

1. `services` on `CompositeVmBuilder`, `GroupVmBuilder`, `AggregateVm1Builder`
   and `AggregateVm2Builder` to `AggregateVm6Builder` accepts any `Dispatcher`:
   `services<D2: Dispatcher>(self, hub, dispatcher: D2)` returns the builder for
   `D2`. Every other field moves unchanged, including the `on_construct`,
   `on_destruct` and `on_current_changed` hooks. `build()` then returns the
   container with the dispatcher type it was given. This is the shape of
   `ComponentVmBuilder::services`.
1. `builder()`, `create(options)` and `Default` stay on the `NullDispatcher`
   form. An existing `.services(hub, NullDispatcher::new())` call compiles
   unchanged.
1. The options factories keep `NullDispatcher`, as chapter 10 §7 requires.

With this change, all eight container builders accept any `Dispatcher`, as the
four builders above already did.

## 3. Consequences

- `services` gains a type parameter. `cargo-semver-checks` 0.51.0 reports
  `method_requires_different_generic_type_params` for each of the eight methods
  against the recorded baseline. The break is recorded under the unreleased
  0.37.0 section of `langs/rust/CHANGELOG.md`.
- The break merges over the failing `public API (cargo-semver-checks)` check
  once, as the owner decided on #1602 on 2026-12-13. The next pull request moves
  `langs/rust/api/baseline-revision` to the merge commit (CONTRIBUTING.md §2.8).
- The statements in ADR-0206 §1 item 6 and ADR-0009 become true for every Rust
  container builder. The `HierarchicalVmBuilder::services` rustdoc, which says
  it accepts any `Dispatcher`, is true as well.
- No spec chapter and no conformance ID changes. The Rust tests in
  `langs/rust/tests/conformance/builders.rs` and `composite_vm.rs` build each of
  these builders with a `ManualDispatcher`, check the site samples, and check
  that `COMP-010` dispatches an async selection through the foreground
  scheduler.
