# ADR 0472 — `useVmCollection` of the React adapter accepts `null`

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (no normative change; `@thekaveh/vmx-react` only)
- **Extends:** [ADR-0341](0341-react-binds-hubless-state-and-null-sources.md) §2 rule 2. Related:
  [ADR-0340](0340-react-list-hooks-coalesce-per-frame.md), #1663, #2999.

## 1. Context

ADR-0341 rule 2 lets `useObservableList` take `null` and return one shared frozen empty array.
`useVmCollection` calls the same internal snapshot hook, which already accepts `null`, but its
parameter type excluded it. A component with an optional `CompositeVM` or `GroupVM` had to mount
a child component to keep its hook call unconditional.

## 2. Decision

`useVmCollection` takes `IVmCollection<TVm> | null`. For `null` it subscribes to nothing and
returns the shared frozen empty array that `useObservableList(null)` returns.

## 3. Consequences

- The two list hooks of the adapter follow one rule.
- The parameter type is wider, so existing call sites type-check unchanged. The API baseline of
  the adapter changes in one line.
- `useVmChildren`, `useDerivedProperty`, `useAsyncResource` and the two command hooks still
  refuse `null`.

## 4. Rejected alternative

- **Keep the child component for an optional collection.** The hooks share one code path, so the
  difference was only a type.
