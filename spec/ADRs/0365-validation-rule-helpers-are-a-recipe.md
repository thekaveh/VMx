# ADR 0365 — VMx ships no validation-rule combinators; rule helpers are a recipe

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no spec text change, no conformance ID)
- **Related:** [ADR-0071](0071-form-validation.md), #381, #382, #323.

## 1. Context

FormVM validation has field validators, then one model validator that can refine or clear field
errors (spec chapter 20 §5). No flavor ships a rule combinator, so fail-fast, conditional and
repeated "required" rules are written by hand. The one consumer example needs only `required`: it
writes five required field names in a tuple and again in five validator calls.

Validator types are defined in every flavor: TypeScript and Python field validators return a message
or nothing, and the model validator returns a field-keyed map synchronously. Rust can already clear
a field error through its clearing model validator.

## 2. Decision

1. VMx ships no validation-rule combinator API in any flavor.
1. The field-then-model order and the model validator's clearing rule of spec chapter 20 §5 stay
   unchanged.
1. A field keeps one message. Several messages per field and typed error codes are out of scope.
1. The FormVM docs page shows three helpers as checked recipes in TypeScript and Python:
   `firstError` (fail fast), `when` (a rule that runs only while a condition holds) and `required`
   (one "Required" validator per named field). They return plain field validators, so they cannot
   change the contract in rule 2.
1. The question reopens when two consumers ship the same combinator set, with their code.

**Why:**

- The helpers are about thirty lines per flavor on the shipped validator types. The recipe tests
  cover the fail-fast order, the conditional rule, `required` and a throwing rule that fails the
  update and leaves the form unchanged.
- ADR-0071 rejected a generic validator service as heavier than the need. A combinator library
  would also fix purity, order and result types in five flavors.

## 3. Consequences

- No library code, public API, spec chapter, conformance ID, version or CHANGELOG changes in any
  flavor.
- The recipes run in the TypeScript and Python unit suites.

## 4. Rejected alternatives

- **A combinator API in core (accumulate, bind, conditional).** A five-flavor surface for a need that
  a thirty-line recipe meets.
- **Several messages per field, or typed error codes.** No consumer evidence.
- **A new order or clearing rule.** It changes shipped behavior that #333 settled.
