# ADR 0288 — A panicking Rust slot factory or projector disposes the fresh candidates

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 06 §6, chapter 08 §2)
- **Extends:** [ADR-0226](0226-rust-refused-population-disposes-fresh-candidates.md) Decision rule 1. Related: [ADR-0224](0224-failed-population-disposes-unowned-candidates.md), #2317.

## 1. Context

ADR-0226 §1 says Rust factories and projectors return values and cannot fail. A Rust factory or
projector can still panic. The runtime already rolls a construct back to `Destructed` on a panic
and resumes it, but the fresh candidates built before the panic were dropped without `dispose()`.
Their `on_dispose` hooks and `own()` cleanups never ran, so a subscription or resource leaked.
C#, Python and TypeScript already dispose the candidates when a factory or projector throws.

## 2. Decision

1. A slot factory that panics in `construct()` or `reconstruct()` fails the population. The earlier
   fresh lazy-slot candidates that nobody owns are disposed with the ADR-0226 cleanup, and the panic
   then resumes.
1. A `ModeledCompositeVm` projector that panics fails the population the same way. The children it
   already projected that nobody owns are disposed, and the panic then resumes.
1. The panic stays a panic. It is not turned into a `VmxError`. No conformance ID is added, because
   Swift factories and projectors cannot fail.

## 3. Consequences

- The fresh candidates of a panicking slot are disposed before the panic leaves the caller.
- The helpers that the cleanup uses stay `pub(crate)`. No public Rust API changes.

## 4. Rejected alternatives

- Keep the leak and document it. It contradicts ADR-0224 and leaves `own()` cleanups unrun.
- Turn the panic into a `VmxError`. It changes the error contract of `construct()`, and the runtime
  resumes panics everywhere else.
- A `Drop` guard that disposes during unwinding. A dispose hook that panics there aborts the process
  (a double panic).
