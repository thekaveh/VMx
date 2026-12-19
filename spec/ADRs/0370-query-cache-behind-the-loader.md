# ADR 0370 — VMx ships no query-cache adapter; a query cache behind the loader is a recipe

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no spec text change, no conformance ID)
- **Related:** [ADR-0100](0100-async-resource-vm.md), [ADR-0238](0238-owner-declared-keyed-resource-driver.md), #386, #366, #387, #323.

## 1. Context

`AsyncResourceVM` owns one loader and no cache. Its docs put caching in the loader. Spec chapter 23
§1 keeps caches out of the resource, and neither retention policy creates a cache (ADR-0100 §2.5).
No flavor, example, docs page or spec chapter uses a query client.

Applications that already use a query cache, such as TanStack Query, need a safe bridge. The
`@tanstack/query-core` package is the framework-neutral core, and it is a JavaScript library with its
own major releases.

## 2. Decision

1. VMx ships no query-cache adapter, cache, TTL or eviction provider, in any flavor or package.
1. A query cache sits behind the `AsyncResourceVM` loader. The cached value is borrowed (no
   `cleanupValue`), the shared request does not take the resource's abort signal, and a
   view-model-owned cache subscription reloads a started resource on invalidation.
1. The state-helpers docs page shows this as a checked TypeScript recipe for TanStack Query ("A Query
   Cache Behind The Loader"). It runs in the private integration-recipes fixture, the only place that
   pins `@tanstack/query-core`.
1. The question reopens when two consumers show, with their code, a cache bridge this recipe cannot
   express.

**Why:**

- The bridge is about forty lines on the shipped surface, and both contracts stay intact. The
  fixture's five tests pass: a fresh hit for a second resource makes no second request, an
  invalidation reloads each started resource once and leaves an idle one, a failure becomes Error
  state, disposing one resource leaves the other and the client working, and a cancelled load does
  not cancel the shared request.
- A published adapter would version against a third-party library's major releases. The fixture is
  private and unpublished, so the pin costs no VMx package a dependency.

## 3. Consequences

- No VMx library code, public API, dependency, spec chapter, conformance ID, version or CHANGELOG
  changes.
- The fixture gains one pinned dependency. Its lock adds only that package.

## 4. Rejected alternatives

- **`fromQueryClient(client, queryOptions, { valueOwnership })` as a published adapter.** No consumer,
  and a new package tied to TanStack majors.
- **Observing query snapshots (a `QueryObserver`) instead of `fetchQuery`.** It duplicates the
  resource's Loading, Ready and Error state.
- **A generic VMx TTL or eviction provider.** The issue rejects it without separate evidence, and
  none exists.
