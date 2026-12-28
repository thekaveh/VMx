# ADR 0495 — Forwarding decorators are customized by overriding the forwarded member

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 09 §1 and §2; no normative change)
- **Related:** [ADR-0059](0059-swift-leaf-area-divergences.md) §2.1, #1769.

## 1. Context

Chapter 09 §2 listed five hooks, `DoGetType()` to `DoGetEnumerator()`, as the override surface of
`ForwardingCompositeVM`. No flavor has a hook of that name. Each flavor overrides the forwarded
member itself.

Chapter 09 §1 said that a subclass overrides any subset of the forwarded members. That is false
for `name` and `hint` in Swift, which are `let` constants (ADR-0059 §2.1).

## 2. Decision

1. The forwarded member is the override surface of both decorators. Chapter 09 §1 lists the
   mechanism and example members of each flavor.
1. Swift decorators cannot override `name` or `hint`. A Swift subclass overrides `modeledHint`.

## 3. Consequences

No behavior, public API or conformance ID changes.

## 4. Rejected alternatives

- **Add the `DoGet…` hooks to every flavor.** They are new public API that no consumer needs.
