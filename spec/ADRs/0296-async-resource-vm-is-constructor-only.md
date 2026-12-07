# ADR 0296 — AsyncResourceVM is constructor-only

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 10 opening and §3, chapter 23 §3, ARES-001; no version bump in this change)
- **Related:** ADR-0100, ADR-0055, ADR-0236, ADR-0238, #1589

## 1. Context

`spec/10-builders.md` opens with "Every VMx VM and command can be constructed via a fluent immutable
builder", but `AsyncResourceVM` has no builder and no `create` options factory in any flavor. Its
constructors are its construction path everywhere. Rust could not set the presentation hint of a
resource: `hint()` returned `""` for every resource, while the other four flavors take `hint`.

## 2. Decision

`AsyncResourceVM` is constructor-only by specification. Chapter 23 §3 lists each flavor's
constructors, and chapter 10 names the type as the exception to the builder rule. A builder would add a
third construction path beside `keyedResource(options)` (ADR-0238) and `member(Type, options)`
(ADR-0236), and five new public types, for a type with four or seven inputs.

Rust adds `AsyncResourceVm::with_hint(name, hint, hub, dispatcher, loader, retention, cleanup)`. The
hint is fixed at construction. The four existing Rust constructors keep their signatures and give the
hint `""`. A consuming `with_hint` method was rejected, because a `Clone` of the resource shares its
component state, so a later call would change the hint of every clone.

## 3. Consequences

- Chapter 10 and chapter 23 state the rule; ARES-001 gains the hint assertion in every flavor.
- Rust gains one associated constructor (additive; no baseline change).
- No new conformance ID, no new builder type, and no change to the other flavors' behaviour.
