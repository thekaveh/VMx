# ADR 0379 — No Solid adapter package; the checked recipe is the supported binding

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0101](0101-hold-rx-and-gate-tc39-signals-interop.md), #396, #394, #342, #323.

## 1. Context

VMx has a checked SolidJS recipe that CI runs against a pinned `solid-js`. No Solid package exists.
The recipe reads its `vm` and `hub` once, and a component that must show another view-model remounts,
as the Solid page already states. No Solid consumer is known: a search of the issues finds Solid only
in recipe, dependency and roadmap tickets. The upstream-candidates plan lists Vue, Svelte and Solid as
executed recipes and records a consumer for Vue only. The recipe is small and already executed: its
component is 47 lines, and CI runs a 150-line test on jsdom. A package has a fixed cost: its own
release jobs, an npm environment, a release guide, an API baseline and a changelog. ADR-0101 §2.2 names
UI adapters and recipes as the interop seam for host frameworks. The issue asked whether to ship a
Solid package, and whether a package should rebind when a reactive `vm` prop changes.

## 2. Decision

1. VMx publishes no Solid adapter package. The checked recipe in `docs/content/integration/solid.md`,
   executed from `examples/typescript/integration-recipes`, stays the supported Solid binding.
1. `vm` and `hub` stay fixed inputs of the recipe's `useVm`. A component that must show another
   view-model remounts, for example inside a keyed `<Show>`.
1. A packaged adapter would need a named consumer outside this repository that uses VMx with Solid and
   shows its binding code.
1. The question reopens when such a consumer shows its binding code.

## 3. Consequences

- Solid users copy the recipe. The recipe stays in the `integration recipes` CI step.
- No API baseline, release job or npm environment is added.

## 4. Rejected alternatives

- **Ship `@thekaveh/vmx-solid` now.** No consumer can pilot it, and the release channel would be
  maintained without users.
- **Change the recipe to accept accessor inputs and resubscribe on change.** No consumer asked, and the
  remount rule covers it.
- **Remove the Solid recipe.** CI already runs it, and it is the only Solid guidance.
