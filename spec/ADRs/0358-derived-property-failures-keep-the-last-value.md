# ADR 0358 — Derived-property failures keep the last value; equality stays fixed, with a comparer recipe

- **Status:** Accepted (clarified by ADR-0483)
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (chapter 15 §4.2 and §6; chapter 03 §3.6; `DPROP-015` to `DPROP-017`)
- **Extends:** [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md).
  Related: [ADR-0011](0011-derived-properties.md), #374, #1767, #1761, #323.

## 1. Context

A `DerivedProperty` that meets a throwing transform behaved five different ways across the
flavors. C# and Python threw into the code that emitted the source and detached. TypeScript
detached. Rust kept the old value. Swift cannot fail. Equality was fixed per flavor, and no
factory took a comparer.

The rule chosen for `SearchableState` already keeps the last snapshot and recomputes on the
next valid term (`docs/maintenance/2026-10-18-open-cross-flavor-decisions.md` §1.2). Chapter 03
§3.6 already defines the stream-fed route for failing subscribers, and chapter 15 §4.1 left a
failing transform or source to this decision.

## 2. Decision

1. **Failure.** A transform that throws, raises or panics stops that recompute only. `Value`
   keeps its value and instance, `ValueChanged` publishes nothing, the property stays
   subscribed, and the failure takes the stream-fed route of chapter 03 §3.6. A failing first
   computation leaves the property without a value until a later computation succeeds. A Rust
   factory computes its first value in the call, so a panic there reaches the caller. A
   failing source ends that source; the property keeps its last value and reports the failure
   on the same route. A completing source changes nothing.
1. **Equality.** No factory takes a comparer. Chapter 15 §6 documents the recipe: the reactive
   library's distinct-until-changed with a comparer before an identity factory. It also
   documents the floating-point outcomes per flavor.
1. **Conformance.** Three new `DPROP` IDs pin these rules in all five flavors: `DPROP-015`
   (the failing transform), `DPROP-016` (the failing or completing source) and `DPROP-017`
   (equality).

**Why:**

- The failure rule matches `SearchableState`. Chapter 03 §3.6 rules 2 and 4 already apply to
  `ValueChanged`.
- Rust already behaves this way for a later panic. A prototype of the TypeScript and Python
  fixes passed their full suites at the base commit.
- A comparer option changes the public factory surface in five flavors. The upstream operator
  gives the same result with shipped API.
- The React hook already reads a missing value as `undefined`, so a failed first computation
  needs no adapter change.

**Rejected:**

- **A comparer option (`{ equals }`) on every factory.** It adds public API in five flavors for
  what one operator does.
- **A separate fallible combinator (`tryDerive`), or a `Result`-valued property.** It adds a
  second type with a second error meaning, and no consumer asked for it.
- **An error channel on `DerivedProperty`.** No other library channel has one, and chapter 03
  §3.6 already defines where stream-fed failures go.
- **Detaching on failure (the C#, Python and TypeScript behavior before this ADR).** One bad
  input freezes the property for good, unlike `SearchableState`.

## 3. Consequences

- C#, Python and TypeScript change one behavior: a failing transform or source no longer
  detaches the property, and the failure is reported on the stream-fed route. Swift and Rust
  change no library code.
- No public API changes.
- Subscribers that relied on the property detaching after a failure now see the last value kept.

## 4. Rejected alternatives

The alternatives are listed under Decision. Each is rejected for the reason given there.
