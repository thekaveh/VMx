# ADR 0366 — VMx ships no schema-to-FormVM adapter; a Standard Schema validator is a recipe

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no spec text change, no conformance ID)
- **Related:** [ADR-0071](0071-form-validation.md), #382, #381, #380, #323.

## 1. Context

FormVM takes hand-written validators and no schema-derived field metadata. Standard Schema v1 is a
small vendor-neutral TypeScript interface that schema libraries implement: `schema["~standard"] .validate(value)` returns a value or a list of issues, and each issue has a message and an optional
path. A schema library could serve as a FormVM model validator through that interface.

Spec chapter 20 calls validation intentionally smaller than a persistence or schema framework.
ADR-0071 kept FormVM validation without adopting a larger schema framework. No flavor, example or
docs page names a schema library. The two consumers in the issue's comment do not need an adapter:
one keeps its own field registry with presentation data, and the other needs only required-field
rules.

## 2. Decision

1. VMx ships no schema adapter package, field-descriptor type or schema dependency in any flavor.
1. A schema becomes a FormVM model validator in application code. The FormVM docs page shows a
   checked TypeScript recipe for Standard Schema v1 ("Validators From A Standard Schema"): dotted path
   keys, `""` for an issue without a path, the first issue per key wins, and an asynchronous schema
   is refused.
1. Presentation metadata (labels, units, ranges, applicability) stays with the application.
1. The question reopens when two consumers that use FormVM show, with their code, a schema mapping
   this recipe cannot express.

**Why:**

- The issue's own test fails for an adapter: its consumers do not both need one.
- The recipe is about 25 lines and works with any library that implements Standard Schema v1,
  without choosing one. The recipe test pins nested and indexed paths, a form-level issue, a
  `__proto__` path, and an asynchronous schema refused at construction.
- A supported adapter needs a five-flavor answer for field identifiers, nested paths, optional
  values and localization, and the other flavors have no shared schema interface.

## 3. Consequences

- No library code, public API, dependency, spec chapter, conformance ID, version or CHANGELOG
  changes in any flavor.
- The recipe runs in the TypeScript unit suite.

## 4. Rejected alternatives

- **A separately versioned adapter package with field descriptors.** It fails the issue's
  two-consumer test, and it adds a package to release and maintain.
- **A dependency on `@standard-schema/spec` or a schema library in the core or an example.** The
  local types suffice.
- **Asynchronous schemas awaited by FormVM.** FormVM validation stays synchronous (ADR-0363 and
  the recipe in §2).
- **Generated validators or descriptors for all five languages.** The issue does not promise them,
  and no consumer asked.
