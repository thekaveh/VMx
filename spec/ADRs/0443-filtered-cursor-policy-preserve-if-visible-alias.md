# ADR 0443 — `PreserveIfVisible` is a deprecated alias of `Clear`, and `SnapToFirst` fills a null current

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 06 §9; chapter 12 `COMP-033`)
- **Amends:** [ADR-0070](0070-filtered-and-scored-composite-views.md). Related:
  [ADR-0207](0207-rust-filtered-views-and-heterogeneous-tree-walks.md),
  [ADR-0333](0333-filtered-composite-first-last-and-wrap.md), #1764.

## 1. Context

A `FilteredCompositeVM` rebuilds `Visible` on each recompute, and its cursor policy then
decides the new `Current` ([chapter 06 §9](../06-composite-vm.md)). `FilteredCursorPolicy`
has three values, but two of them are the same. `Clear` and `PreserveIfVisible` both keep a
visible current item, clear a hidden one, and start with no current item. Chapter 06 gave
them one behavior in different words, and all five flavors implement one behavior. A
consumer who picks `PreserveIfVisible` gets `Clear` and no warning.

Chapter 06 also said too little about `SnapToFirst`. It named only a current item that is
filtered out. All five flavors also select the first visible item while `Current` is null, so
a `SetCurrent(null)` lasts only until the next recompute.

`COMP-033` tested `SnapToFirst` and `Clear` for a hidden current item, and nothing else.

## 2. Decision

1. `PreserveIfVisible` is a deprecated alias of `Clear`. Every flavor keeps the member, its
   value and its position, and marks it deprecated. The next table shows the marker.
1. Under `SnapToFirst`, a recompute selects the first visible item when `Current` is null or
   filtered out. `Current` is null when nothing is visible.
1. Under every policy, a current item that stays visible stays current.
1. `COMP-033` covers the three policies and the null case.

| Flavor     | Marker on the member                       | A consumer sees                         |
| ---------- | ------------------------------------------ | --------------------------------------- |
| C#         | `[Obsolete]`                               | compiler warning `CS0618`               |
| Python     | the view constructor calls `warnings.warn` | `DeprecationWarning` at construction    |
| TypeScript | `@deprecated`                              | a mark in the editor, or a lint message |
| Swift      | `@available(*, deprecated)`                | a compiler warning                      |
| Rust       | `#[deprecated]`                            | a compiler warning                      |

Python enum members have no deprecation marker, so the constructor warns. The warning names
the code that builds the view. By default, Python shows a `DeprecationWarning` only when it
names code in `__main__`, so a warning that names library code stays hidden. A fixed
`stacklevel` would name library code for a scored view and for a generic alias such as
`FilteredCompositeVM[ItemVM]`.

## 3. Consequences

- `Visible`, `Current` and the notifications behave as before in every flavor. A consumer
  replaces `PreserveIfVisible` with `Clear`.
- A build that turns warnings into errors fails until the consumer makes that change.
- A later major release of each package can remove the member. That needs its own change.
- Rust `with_order` is a construction step. On a view in use it still resets `Current` to
  the start state, as its API documentation says.

## 4. Rejected alternatives

- **Give `PreserveIfVisible` its own meaning.** No consumer needs one. A new meaning either
  changes `Clear` for its users, or keeps a hidden item current, which breaks the rule that
  `Current` is a visible item (`COMP-030`).
- **Remove the member now.** That breaks five packages and gives no new behavior.
