# ADR 0299 — Every flavor's containers start factory-populated children during population

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 02 §6, chapter 06 §5 and chapter 08 §2 text; no conformance ID changes)
- **Extends:** [ADR-0204](0204-rust-container-builders-and-members.md) Decision rule 1.
- **Related:** [ADR-0161](0161-reverse-child-destruct-order.md), #2418, #2429.

## 1. Context

Chapter 02 §6 said the Rust composites and groups drive their children sequentially. Since #2418
(PR #2421), the Rust builder `CompositeVm` and `GroupVm` construct each child inside the population,
so a failing later child rolls the population back (chapter 06 §4.2). A background child's
`construct()` returns while it is `Constructing`, so the next child starts at once.

## 2. Decision

1. **Population starts each child.** In every flavor, a composite or group that populates children from
   a factory calls each child's construct inside the population. Background children in that container
   can therefore run concurrently. Aggregates still drive their slots sequentially. The child order stays
   unspecified (chapter 02 §6).

## 3. Consequences

- The chapter 02 §6, chapter 06 §5 and chapter 08 §2 sentences change; no code changes.
- The Rust test `a_built_composite_starts_background_children_concurrently` pins the behaviour.
- No conformance ID, because the order stays unspecified.

## 4. Rejected alternatives

- Make both Rust `attach_population` loops wait for each background child, so Rust drives children sequentially. The membership transaction would stay open across the waits, which needs its own design, and Rust would again differ from the other four flavors.
