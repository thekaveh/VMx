# ADR 0359 — No builder diagnostics API; a reusable builder recipe is a plain function

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0112](0112-options-factories-retain-partial-services.md),
  [ADR-0326](0326-consumer-view-models-use-their-constructors.md), #375, #144, #323.

## 1. Context

Every VMx builder's `build()` stops at the first missing required field. No builder has a
side-effect-free `validate()` or `tryBuild()`. The roadmap asked for accumulated diagnostics
and for reusable configuration recipes.

The required fields are few: chapter 10 §3 lists one to three per family. The TypeScript
options types already mark the required fields, so `tsc` reports every missing field of an
options object at once. A search of the repository finds no `validate()`, `tryBuild()` or
`try_build()` builder method. Examples call `Require` only inside their own builders.

## 2. Decision

1. VMx adds no `validate()`, `tryBuild()`, diagnostics list or recipe type to any builder
   family. `build()` keeps its first-missing-field error and its order (chapter 10 §3,
   ADR-0112).
1. A reusable configuration is a plain function from a builder to a builder. Builders are
   immutable (chapter 10 §1), so each call returns a new builder, two builds never share a
   view-model, and a setter called after the recipe replaces the recipe's value for
   replacing setters.

The builders docs page shows the recipe with checked TypeScript and Python snippets, and
`langs/typescript/tests/unit/builderRecipe.test.ts` and
`langs/python/tests/unit/components/test_builder_recipe.py` pin them.

**Why:**

- Little needs accumulating: each family has one to three required fields.
- A compiler already reports missing options fields in TypeScript, and no tool or consumer
  needs a non-building check.
- A `validate()` in five flavors and every builder type would be a second validation path to
  keep in step with `build()`, for no measured need.
- The recipe needs no API. A plain function composes, types and overrides the same way.

## 3. Consequences

- No API change, no conformance ID, and no chapter 10 change.
- Authors have one documented way to share builder configuration.

## 4. Rejected alternatives

- **`validate()` returning all missing fields.** It is a parallel validation path in five
  flavors and every family, with no consumer.
- **`tryBuild()` returning a result.** Rust's `build()` already returns `VmxResult`, and the
  other flavors catch one typed error.
- **A recipe type (`BuilderRecipe<T>`).** A plain function does the same work with no new
  export.
- **Type-state builders that make every required field a compile error.** The scope of the
  original issue already excludes them.
