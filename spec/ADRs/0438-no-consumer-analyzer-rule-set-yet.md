# ADR 0438 — VMx ships no consumer analyzer rule set yet

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md),
  [ADR-0235](0235-commands-created-and-owned-with-tracked-predicates.md), #1682,
  #1684, #1685.

## 1. Context

The anti-pattern catalog (docs §6.10, #1682) lists hand-written shapes that repeat what a
shipped VMx primitive does. Each entry gives the cost, the replacement in every flavor and a
checked snippet. Four entries named an analyzer rule, proposed in #1684, as their detector.
No flavor ships such a rule.

#1684 records two unpublished prototypes that read syntax only, without type information.
They marked 127 review points in aws-tui, 92 in a private TypeScript application and 44 in
the VMx examples and starters. At least three of the aws-tui points were wrong: one injected
object, and two Textual widgets that were counted as view-models. Nobody measured the
precision.

Registered reactive state (ADR-0234) changes several of these shapes, such as hand-written
change notification and property names in strings. Its code is merged in every flavor but is
still internal. Chapter 24 makes it public (#2168).

## 2. Decision

1. VMx ships no analyzer rule set for consumers now: no Roslyn analyzer, ESLint plugin,
   flake8 or Ruff plugin, SwiftLint rule set or Clippy lint.
1. The repository gets no scanner of `examples/` and `starters/` for these shapes.
1. The catalog is the guidance, and review finds the shapes.

## 3. Consequences

- The four "Detected by" lines of the catalog say review.
- No package, CI step, conformance family, library code or public API changes.

## 4. Rejected alternatives

- **A first rule set in every flavor.** It adds five packages, each with its own release
  line, for two known consumers and with no precision bar.
- **One flavor first, as a Python `ast` or a TypeScript ESLint rule set.** It is still a new
  package, and its rules would target shapes that registered state changes.
- **A scanner in the repository's CI.** Each of the 44 points needs a judgment to repair or
  to allow. The checked snippets already keep the documented replacements correct.
- **An analyzer family in chapter 12.** An analyzer is tooling, not library behavior.

ADR-0235 §4 also rejected documentation with a lint rule as the answer to command ownership.

## 5. Reopen conditions

Reopen this decision when all three are true:

1. Registered state is public in a release of the flavor that the rule targets.
1. A rule with type information has a measured precision on two consumer code bases. The ADR
   that reopens this decision states the bar.
1. A consumer asks for the rule in an issue.
