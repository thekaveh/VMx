# ADR 0287 — A token pager load with an empty page publishes no Reset

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 21 §6.2 and §8; chapter 12 `COL-078`)
- **Clarifies:** [ADR-0069](0069-token-paged-composition.md). Related: ADR-0037, #2310.

## 1. Context

`LoadMoreCommand` of `TokenPagedComposition` fetches a page and appends it. When the page was
empty, Rust published no `Reset`, while C#, Python, TypeScript and Swift published one. Chapter 21
§6.2 says a load "emits a coarse `Reset`", and `COL-029` ties the `Reset` to a load that
"effectively mutates" the accumulator. The divergence had no reason behind it.

## 2. Decision

A load whose page has no items does not mutate the accumulator, so it publishes no
`CollectionChanged` event. It still stores the next token and publishes the `Items`, `CurrentToken`
and `HasMore` property notifications, in that order, and re-signals both commands'
`CanExecuteChanged`. This is the same sequence a refresh that does not mutate publishes.

**Why:** it is the rule VMx already uses wherever nothing changed: §6.2 for a refresh that does not
mutate the accumulator, chapter 21 §3.3 and ADR-0037 ("Clearing an empty list changes nothing and
emits nothing"), and §3.5 (an empty batch emits no `Reset`). A `Reset` tells a bound list control to
rebuild its whole view, so an empty last page with no continuation token rebuilt the view for no
change. The property notifications still fire, so a consumer that watches `HasMore` or the commands
still learns that the load finished.

## 3. Consequences

- C#, Python, TypeScript and Swift change one branch each in the load path. Rust is unchanged.
- `COL-078` tests the sequence in all five flavors.

## 4. Rejected alternatives

- Make Rust always publish `Reset`. It keeps a `Reset` that announces no change, against §6.2's
  refresh rule and ADR-0037.
- Keep the divergence and record it in ADR-0009. It is a difference with no reason behind it.
