# ADR 0357 — No typed tuple or record helper; many typed sources use the combine-latest recipe

- **Status:** Accepted
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0011](0011-derived-properties.md),
  [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md), #373, #1767,
  #364, #323.

## 1. Context

The typed `DerivedProperty` factories stop at five sources. The N-source factories erase
each source's type: TypeScript uses `unknown`, C# uses `object?`, Python uses `object` and
Swift uses `Any`. Rust requires one shared type for all sources. The roadmap asked for
typed `combineTuple` and `combineRecord` helpers.

Each flavor already composes six or more typed sources into one typed stream with its
reactive library. A one- or two-source factory can then take that stream. The only
N-source calls in the examples pass one source, with a cast in the Python example.

## 2. Decision

1. VMx adds no `combineTuple`, `combineRecord` or similar helper, and no typed factory
   above five sources.
1. For more than five typed sources, combine the sources with the reactive library's typed
   combine-latest, and pass the combined stream to a one- or two-source factory. The
   combine-latest calls are TypeScript `combineLatest({...})`, Python `rx.combine_latest`
   in groups of up to four, C# `Observable.CombineLatest` with a selector, and Swift
   `combineLatest` in groups of up to four. Rust nests two typed factories through
   `value_changes()`.
1. The derived property's own equality (chapter 15 §6) and disposal apply unchanged,
   because the factory sees one source. The empty-source rule is out of scope here:
   [#1767](https://github.com/thekaveh/VMx/issues/1767) stated it in chapter 15 §2.

The recipe is pinned by one test per flavor, and `docs/content/primitives/state-reactive-helpers.md`
shows it.

**Why:**

- The recipe keeps every type with shipped API. A TypeScript prototype over six sources
  passed the test typecheck, and a misuse line was a real type error. A Python prototype
  passed `mypy --strict`, and mypy flagged an `int` misuse. A Rust prototype nested two
  factories and passed.
- A helper would only rename library operators. rxjs, reactivex, System.Reactive and Combine
  already define combine-latest.
- No consumer needs more than five typed sources.
- ADR-0234 §2.8 rule 4 keeps `DerivedProperty` the stream-composition primitive. A registered
  computed property (ADR-0234) gives view-model state typed inputs with no source list.

## 3. Consequences

- No API change, no conformance ID, and no chapter 15 change.
- Authors who need more than five typed sources have a checked recipe in every flavor.

## 4. Rejected alternatives

- **`combineTuple` and `combineRecord` in five flavors.** They duplicate library operators
  and add exports and conformance IDs in five flavors, with no consumer.
- **Typed factories `fromSix` and above.** The arity grows without bound; the recipe covers
  any count.
- **Typed variadic generics for `fromSources`.** This is a breaking change to a released
  signature in four flavors, and Swift and Rust cannot express it without macros.
