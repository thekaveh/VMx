# ADR 0341 — The React adapter binds hub-less state and accepts null sources

- **Status:** Accepted (§2 rule 2 extended by ADR-0472)
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (no normative change; `@thekaveh/vmx-react` only)
- **Related:** [ADR-0193](0193-collection-views-positions-and-python-reverse.md),
  #1663, #1651, #1662 (ADR-0340).

## 1. Context

`@thekaveh/vmx-react` binds a VMx object through its hub: `useVm(vm)` re-renders
on the hub messages that the VM sends. A hub-less state type announces change on
its own rxjs `Observable` instead: `DiscriminatorVM`, `ExpandableState`,
`FilteredCompositeVM`, `TreeSelection` and `PagedComposition`. The adapter had no
hook for them, so applications wrote external-store bindings by hand or passed
stand-in VMs to keep hooks unconditional.

Every hook also rejected `null`, so an optional VM forced a child component.
`useObservableList` took `ObservableList<T>`, and `ObservableDictionary.keys1`
and `keys2` return `ReadOnlyObservableList<T>` (ADR-0193), which has `#private`
members and is not assignable to it.

## 2. Decision

1. `useObservableState(source, changed, read, equality?)` binds a hub-less state.
   It subscribes once per `source` to `changed(source)` and returns
   `read(source)`, re-rendering when the value differs under `equality` (default
   `Object.is`). The source keys the subscription, not the stream: the TypeScript
   getters, such as `activeChanged`, return a new `asObservable()` on each read,
   so a hook keyed on the stream would resubscribe on every render.
1. `null` is accepted by `useVm` (the whole-VM and the selector forms),
   `useObservableList` and `useObservableState`. A `null` source subscribes to
   nothing and never calls the selector or `read`. `useVm(null)` and
   `useVm(null, selector)` return `null`; `useObservableState(null, ...)` returns
   `null`; `useObservableList(null)` returns one shared frozen empty array.
1. `useObservableList` takes `ListSource<T>`, which is
   `Pick<ObservableList<T>, "collectionChanged" | "toArray">`. `ObservableList<T>`
   and `ReadOnlyObservableList<T>` both match it. The shared snapshot hook of
   ADR-0340 takes `source | null`, and it keeps the one-copy-per-version rule and
   the `"frame"` option.
1. `SearchableState` is not bound. It has no getter for its filtered array, so
   there is nothing for `read` to return; it stays forwarded through the owning
   VM (spec 14 §3 rule 6).

## 3. Consequences

- A hub-less state binds in one call. The hand-written bindings and the stand-in
  VMs of applications become unnecessary, and one hook covers every hub-less type,
  including a later one.
- A component keeps its hooks unconditional while a VM is optional. The React
  documentation no longer says that `null` is forbidden.
- Non-null call sites type-check unchanged; the API baseline gains the new
  overloads and the `ListSource` type.
- A `null` source costs no hub subscription: the migration test counts zero
  subscriptions while the source is `null`.

## 4. Rejected alternatives

- Typed hooks per state type (`useTreeSelection`, `useDiscriminator`): each is a
  line over the generic hook, and every new type would need one more.
- A hook keyed on the stream, `useObservableState(changed, read)`: it
  resubscribes on each render, because the getters return a new observable.
- Calling the selector with `null`: every selector and equality would need a
  null branch.
- Forwarding as the only pattern: it keeps the hand-written bindings and the
  stand-in VMs.
- Binding `SearchableState` now: it has no getter for its filtered array.
