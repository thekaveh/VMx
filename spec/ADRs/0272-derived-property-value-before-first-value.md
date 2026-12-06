# ADR 0272 — DerivedProperty has no value before its sources emit, and states its write-back forms and disposal

- **Status:** Accepted
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 15 §1 to §5, §8 and §9; chapter 12 `DPROP-014`)
- **Extends:** [ADR-0011](0011-derived-properties.md). Related: ADR-0009 §2.34, #1767.

## 1. Context

Chapter 15 omitted what `DerivedProperty.Value` returns before every source has emitted,
the silent first value, the one-sided write-back cases and the empty-source-list outcome.
It called a write after `Dispose` "implementation defined", though all five flavors raise.
It kept a superseded source example, two disposal points and an outdated recipe.

## 2. Decision

Chapter 15 §2.1 states the shipped behavior: a read of `Value` raises before every source
has emitted, the first value is stored without a `ValueChanged` emission, and an empty
source list is an error. §5 gives the outcome of each validator and write-back
configuration. §4 states one disposal rule, from chapter 02 §2.2 and §2.3. `DPROP-014`
pins the read-before-first-value rule in all five flavors.

## 3. Consequences

- No behavior change. The flavors already behave as chapter 15 now states.
- One new conformance ID, and each flavor's test covers it.

## 4. Rejected alternatives

- Making `Value` return a default before the first value. It would hide a missing source
  from the consumer.
- Leaving the write-after-dispose case open. All five flavors raise, so the spec states it.
