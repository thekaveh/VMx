# ADR 0269 — CompositeCommand runs children in order and stops at a throwing child

- **Status:** Accepted
- **Date:** 2026-12-05
- **Spec version:** 3.30.0 (chapter 04 §8.1 and §8.2; chapter 12 `CMDD-002` and `CMDD-020`)
- **Clarifies:** [ADR-0012](0012-command-decorators.md). Related: ADR-0134, ADR-0184, #1760.

## 1. Context

Chapter 04 §8.1 did not state the order in which `CompositeCommand` runs its children,
or what a throw from a child's `Execute` does to the later children. All five flavors
run the children in constructor order, and such a throw ends the loop. §8.2 did not say
that the decorator's post-action runs when the inner command throws; only §8.4 did.

## 2. Decision

§8.1 states that `Execute` visits the inner commands in constructor order and invokes
each one whose `CanExecute` is `true`. An exception from an inner command's `Execute`
propagates to the caller, and the later inner commands do not run. A Swift command
cannot throw (ADR-0184). `CMDD-002` states the order it checks.

§8.2 step 4 states that, once the pre-execution action has run, the post-execution action
runs exactly once on every exit path, including when the inner command throws.

Chapter 12 gains `CMDD-020`, "CompositeCommand stops at a child whose Execute throws".
A child whose `CanExecute` throws is not covered: a relay command's predicate exception
only disables the child (§2).

## 3. Consequences

- No behavior change in any flavor. The spec states the behavior that the code already has.
- One new conformance ID. Each flavor's test runs a composite with a throwing middle child.
