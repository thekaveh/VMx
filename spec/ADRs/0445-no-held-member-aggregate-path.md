# ADR 0445 — Aggregate slot factories return new instances; no held-member aggregate path

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 08 §2; no text change)
- **Related:** [ADR-0107](0107-atomic-container-ownership-transfer.md),
  [ADR-0162](0162-supported-child-transition-helper.md),
  [ADR-0226](0226-rust-refused-population-disposes-fresh-candidates.md), #1766, #1904, #2786.

## 1. Context

An aggregate calls each lazy slot factory on every `construct()`
([chapter 08 §2](../08-aggregate-vm.md)). `destruct()` keeps each slot and its parent link.
A factory that returns a held view-model therefore works once. After a `destruct()`, the next
`construct()` fails, because the ownership check refuses an instance that already has a
parent (ADR-0107). The slot keeps the old instance, and nothing is disposed.

Every flavor behaves this way. The aggregate family page showed a held instance in all five
examples, so a reader who copied one got an aggregate that cannot construct a second time.

## 2. Decision

1. A lazy slot factory returns a new, unowned instance on every call.
1. VMx adds no aggregate that keeps members that the caller creates once. These paths do that
   already:
   - In C#, Python, TypeScript and Swift, a component view-model owns its members with the
     child-transition and member-disposal helpers of ADR-0162.
   - In every flavor, a `GroupVM` holds homogeneous members. Its children factory runs once.
   - In Rust, `AggregateVmN::new`, `try_new`, `with_services` and `try_with_services` take the
     members as values, and their slots keep them on every construct (ADR-0226).

## 3. Consequences

- The aggregate family page states the rule and names the three paths. Its examples create
  the members in the factories.
- One plain test in each flavor pins the refused second `construct()`.
- No library code, public API or conformance ID changes.

## 4. Rejected alternatives

- **A held-member factory in C#, Python, TypeScript and Swift,** such as
  `AggregateVM4.of(options, c1, c2, c3, c4)`. It adds public API in four flavors and needs new
  `reconstruct()` rules that contradict `AGG-007`. The helpers of ADR-0162 already serve the
  need.
- **An ownership check that accepts a candidate which the same aggregate owns.** It weakens
  the single-owner rule of ADR-0107 and reverses the refusal that `AGG-007` requires.
