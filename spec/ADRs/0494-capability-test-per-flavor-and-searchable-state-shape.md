# ADR 0494 — Each flavor's capability test, the TypeScript declaration, and the SearchableState shape

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 14 §2.5, §2.6, §3 and §4; chapter 13 §5; chapter 06 §8 and §9)
- **Related:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md) §2.6,
  [ADR-0010](0010-capability-micro-interfaces.md),
  [ADR-0014](0014-search-and-filter.md),
  [ADR-0022](0022-filterable-capability.md),
  [ADR-0059](0059-swift-leaf-area-divergences.md) §2.3,
  [ADR-0345](0345-typescript-typed-capability-check-and-no-projection.md), #1768.

## 1. Context

- Chapter 14 §4 wrote a capability test as `vm is ISelectable`. The real test differs per flavor.
  No chapter named the TypeScript functions `declareCapabilities`, `hasCapability` and
  `asCapability`. A TypeScript node that exposes `isExpanded` without the declaration is never
  collapsed for `walkExpanded`, and the docs recipe left the declaration out.
- Chapter 14 §2.5 said that `SearchTerm` emits a `PropertyChangedMessage`. Rule 6 leaves that to
  the implementing class, and `SearchableState` has no hub.
- Chapter 06 §8 listed the constructor arguments of `SearchableState` as members, and named a
  builder that no flavor ships.
- Chapter 14 rule 5 cited the wrong section of ADR-0059, and did not name the two Python
  capabilities without the `I` prefix. No text said that no VMx type implements `IFilterable`.

## 2. Decision

1. Chapter 14 §4 lists the capability test of each flavor. "Implements a capability" means that
   test. In TypeScript, a class implements a capability only after it calls `declareCapabilities`.
1. Chapter 13 §5 says the same for `walk_expanded`.
1. Chapter 06 §8 separates the constructor arguments of `SearchableState` from its members, and
   names the four Rust constructors.
1. Chapter 14 §2.5, §2.6 and rule 5, and chapter 06 §9, state the facts of §1.

## 3. Consequences

- No behavior, public API or conformance ID changes.
- Two TypeScript unit tests check `walkExpanded` for a declared and an undeclared collapsed node.
- The TypeScript recipe in the docs declares `IExpandable`.

## 4. Rejected alternatives

- **List the TypeScript walk as a divergence in ADR-0009.** Every flavor uses its own capability
  test, so the rule is the same.
- **Detect `IExpandable` by its shape in TypeScript.** That breaks chapter 14 rule 2 and
  `CAP-020`.
