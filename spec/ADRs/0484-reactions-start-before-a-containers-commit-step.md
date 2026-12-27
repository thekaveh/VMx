# ADR 0484 — Reactions start before a container's commit step, which commits the status nodes

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (decision record; chapter 24 states the rules when the
  flavors land)
- **Clarifies:** [ADR-0237](0237-construct-scoped-reactions.md) and
  [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md) §2.5 rule 3.
  Related: [ADR-0186](0186-container-construct-walk-counts-members-only.md), #3099, #2148,
  #2149, #2168.

## 1. Context

The construct walk of a container ends with a *commit step*. It writes `Constructed` under the
membership gate, and the publication follows when the transition completes (chapter 06 §5.1).
Between the two, the flavors gave different answers with native tracking on:

- A setup of a constructed-kind reaction read `Constructing` in Swift and `Constructed` in
  Rust.
- A computed over `IsConstructed` was current in C# and Swift. In Python and Rust it was
  still false, and the plain getter was true.

## 2. Decision

1. In every flavor, the constructed-kind reactions of a container start before its commit step.
   A setup, a handler and a first run read `Constructing`.
1. The commit step commits the native nodes `status` and `isConstructed` when it writes the
   status. The publication commits nothing more. It settles the two nodes, so a computed over
   one of them is announced once, after the status message.
1. The commit step can still join a late child, for example one that a setup added. When that
   child fails, the started reactions stop, last in first out, before the container rolls back.

## 3. Consequences

- Between the commit step and the publication, a computed agrees with the plain getter.
- Rust and Python change. In Rust, the member walk of a container now also comes before the
  commit step, as in Swift. C# and Swift already follow their part.
- C# and Python have no reactions yet. #2148 and #2149 place the starts before the commit step.
- TypeScript has no time between the two (chapter 06 §5.1).
- With native tracking off, the order of Rust does not change. Native tracking is off by
  default, so no released behavior changes. No conformance ID is added.

## 4. Rejected alternatives

- **Record the differences in ADR-0009.** A setup would read another status in each flavor.
- **In Rust, return the published status from every read while a start runs.** The commit step
  has then already closed the walk, so a child that a setup adds would not join it, and a
  computed that was read after the commit step would disagree with the getter.
