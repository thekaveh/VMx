# ADR 0378 — No Svelte adapter package; the checked recipe is the supported binding

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0101](0101-hold-rx-and-gate-tc39-signals-interop.md), #395, #394, #323.

## 1. Context

VMx has a checked Svelte recipe: a store and a Svelte 5 runes component. CI runs the recipe's tests on
jsdom against a pinned Svelte version. No Svelte package exists. The React package has three consumer
pilots, and the Vue package (#394) has one consumer with 19 binding files. No Svelte consumer is known:
a search of the issues finds Svelte only in recipe and roadmap tickets. The upstream-candidates plan
lists Vue, Svelte and Solid as executed recipes and records a consumer for Vue only.

The recipe is small and already executed: the store is 44 lines, the runes component 47 lines, and CI
runs 384 lines of tests against Svelte 5.59.1. A package has a fixed cost: its own release jobs, an npm
environment, a release guide, an API baseline and a changelog. ADR-0101 §2.2 names UI adapters and
recipes as the interop seam for host frameworks, and a checked recipe meets it. The issue asked whether
to ship a Svelte package.

## 2. Decision

1. VMx publishes no Svelte adapter package. The checked recipe in `docs/content/integration/svelte.md`,
   executed from `examples/typescript/integration-recipes`, stays the supported Svelte binding.
1. The checked recipe is the supported Svelte binding. A packaged adapter would need a named consumer
   outside this repository that uses VMx with Svelte and shows its binding code.
1. The question reopens when such a consumer shows its binding code, as the React package had three
   consumer pilots before it shipped.

## 3. Consequences

- Svelte users copy the recipe. The recipe stays in the `integration recipes` CI step.
- No API baseline, release job or npm environment is added.

## 4. Rejected alternatives

- **Ship `@thekaveh/vmx-svelte` now.** No consumer can pilot it, and the release channel, Dependabot
  updates and API baseline would be maintained without users.
- **A runes-only package.** The runes component is already a checked recipe.
- **Remove the Svelte recipe.** CI already runs it, and removing it removes the only Svelte guidance.
