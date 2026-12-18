# ADR 0415 — DerivedProperty pull recompute and model alias not adopted

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (teaching ADR; no code change)
- **Related:** [ADR-0011](0011-derived-properties.md),
  [ADR-0040](0040-iproperty-not-adopted.md),
  [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md), #142, #80,
  #100.

## 1. Context

- #142 asked for one of two options. Option A adds an imperative recompute to
  `DerivedProperty` and a read-only `.model` alias of `value`. Option B adds a React adapter
  that subscribes to `valueChanged`.
- The only consumer evidence came from Tableau. Its inputs were already observable. Its
  workaround existed because its React shell pulled snapshots instead of subscribing to
  `valueChanged`.
- The maintainer comment of 2026-07-26 deferred #142. Its first prerequisite: prove that a
  real consumer still needs a pull recompute after it adopts the push subscription path. The
  others were a five-flavor spec decision and conformance tests for readiness, distinct
  emission, re-entrant source changes, disposal and write-back.
- Option B shipped. `@thekaveh/vmx-react` exports `useDerivedProperty`, which subscribes to
  `valueChanged` (`packages/react/src/useDerivedProperty.ts`), and #80 closed as completed.
  No consumer has reported a need for a pull recompute since.
- ADR-0234 §2.8 rule 7 left #142 a separate question. It gives registered computed state an
  `invalidate()` for inputs outside the dependency graph.

## 2. Decision

### 2.1 No pull recompute and no model alias

`DerivedProperty` gets neither a pull recompute nor a `.model` alias, in any flavor. The
supported way to recompute on demand is a refresh source added to the sources. The supported
read is `value`. Rust `DerivedProperty::recompute` keeps its current meaning: it applies a
transform to the stored value.

### 2.2 Reasons

- The 2026-07-26 bar was not met. The only consumer has observable inputs, and the push path
  shipped as `useDerivedProperty` (#80).
- A refresh source already gives a pull recompute with the existing semantics. The
  derivation runs again against the latest source values. Equal results are still skipped
  (TypeScript compares with `Object.is`). `dispose()` releases the refresh subscription. No
  flavor needs a new member.
- ADR-0234 gives registered computed state an `invalidate()`. Derivations over view-model
  state move there. A second pull entry point on `DerivedProperty` would duplicate it.
- A `.model` alias is a second name for `value`. `model` already means the domain object of a
  `ComponentVMOf`, not a derived value. #100, a second derived type, closed as not planned
  for the same reason: one concept, one name.
- The name `recompute` already means something else in Rust.

### 2.3 Refresh source

A refresh source is an extra source stream whose only job is to emit when the caller wants a
recompute. The caller adds it to the sources of the derived property, ignores its value in
the transform, and pushes to it after an input that is not a stream changes. The transform
then runs with the latest values of the other sources, an equal result emits nothing, and
disposal releases the refresh source with the other sources. TypeScript, C# and Python use a
`BehaviorSubject`, Swift uses a `CurrentValueSubject<Void, Never>`, and Rust uses a
`ValueStream<()>` and sends `()` to it.

## 3. Consequences

- Chapter 15 is unchanged. Every `DerivedProperty` member and every `DPROP-*` test stays as
  it is. No conformance ID is added.
- The refresh source is the supported pattern. The docs page
  `docs/content/primitives/state-reactive-helpers.md` §6.5.5.7 shows it, and
  `langs/typescript/tests/unit/propertyMessageRecipes.test.ts` runs it as the
  `derived-refresh` region.
- Rust `DerivedProperty::recompute` keeps its signature and meaning.
- Registered computed state uses `invalidate()` (ADR-0234) when chapter 24 lands.
- #142 closes as not planned.

## 4. Rejected alternatives

- Option A, an imperative `recompute()` or `refresh()` on `DerivedProperty` in all flavors:
  it duplicates the refresh source and the `invalidate()` of ADR-0234, and no consumer needs
  it after the push path.
- Option A, a read-only `model` alias of `value`: a second name for one value, and it clashes
  with `ComponentVMOf.model`.
- Renaming Rust `recompute`: a breaking change with no gain.
- A new derived type with refresh built in: rejected earlier in #100.
