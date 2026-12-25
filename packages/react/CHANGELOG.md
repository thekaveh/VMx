# Changelog

All notable changes to `@thekaveh/vmx-react` are documented here. The adapter
uses independent [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.0] - unreleased source version

First npm release since 0.1.1. The `react-v0.1.2` tag never reached npm, so
this package also contains the changes in the 0.1.2 section of
`packages/react/CHANGELOG.md`.

### Added

- `useCommand` and `useParameterizedCommand` return `blockedReason` and re-render when it changes (#616).

- `useParameterizedCommand(command, parameter, options?)` binds an
  `ICommandOf<T>`. `canExecute` re-reads `canExecute(parameter)` on
  `canExecuteChanged` and when `parameter` changes, and `execute` passes
  `parameter`. `onError` behaves as in `useCommand`, which keeps its signature.

- `useVmChildren(node)` returns a snapshot of a `HierarchicalVM`'s children. It
  refreshes on add, remove, reparent away, and `invalidateChildren()`. The
  reparent-away and remove cases need the children to publish on the node's hub.

- `useCommand(command, { onError })` calls `onError` with each failure that
  the command sends on its `errors` channel while the component is mounted
  (#1394). The new `UseCommandOptions` type describes the option.

- `useFormVm(form, store)` binds a `FormVM`: `model`, `snapshot`, `isDirty`,
  `isValid`, `errors`, and the last command-path `approveError` (#1651).

- `useObservableList` and `useVmCollection` take `{ schedule: "frame" }` and
  re-render at most once per animation frame (#1662).

- `useObservableState(source, changed, read, equality?)` binds a VMx object
  without a hub (#1663).

- `useVm`, `useObservableList`, `useVmCollection`, `useObservableState` and
  `useFormVm` accept a `null` source (#1663, #1651, #2999).

### Changed

- `useObservableList` takes `ListSource<T>`, so the read-only key views of
  `ObservableDictionary` bind without a cast (#1663).

- `useObservableList` and `useVmCollection` copy the collection once per render
  instead of once per event (#1662).

- `useObservableList` subscribes once, to `ObservableList.collectionChanged`
  (ADR-0304, #1632), instead of its four granular streams. It re-renders on the
  same changes. The member first ships in `@thekaveh/vmx` 3.31.0, so the peer
  range moved to `^3.31.0`; with `^3.30.0` the hook would fail on an older core.

- The `@thekaveh/vmx` peer range is now `^3.31.0`; it was `^3.24.1` (#1357).
  `useVm` and `createVmxStore` see `CompositeVM` and `GroupVM` membership
  changes only through hub messages, and the core sends those messages from
  3.27.0. Version 3.30.0 is the lowest published core that sends them. With
  an older core, a `useVm(composite, (c) => c.count)` selector could stay
  stale after `add`.

### Fixed

- The locked development dependency graph uses `minimatch` 11.0.10, which removes the
  glob-pattern denial-of-service advisories GHSA-g3hv-75wg-m249 and
  GHSA-cf2h-pxjq-68xw (#2413). ESLint 10.15.0 and typescript-eslint 8.73.0
  declare `minimatch` `^11`, so no `overrides` entry is needed (#1389). The
  published package does not depend on `minimatch`.
- A `useCommand` binding to a disposed `DecoratorCommand`, `CompositeCommand`
  or `ConfirmationDecoratorCommand` now renders as disabled. The adapter code
  is unchanged; this needs the next `@thekaveh/vmx` release, where those
  wrappers notify on `dispose()` (#771).
- `useVm` re-renders a component bound to a forwarding decorator (#1350).
  The wrapped VM sends every hub message, so the hook now also matches the
  senders that the decorator's public `wrappedBase` chain reaches, including
  nested decorators. A message from another VM on the same hub still causes
  no re-render. `ForwardingComponentVM` works with every `@thekaveh/vmx` in
  the peer range; `ForwardingCompositeVM` needs the next `@thekaveh/vmx`
  release, which adds its `wrappedBase` (ADR-0213).
- A failed `AsyncRelayCommand` bound with `useCommand` no longer has to fail
  silently. Before, the hook had no way to observe the command's `errors`
  channel, so a rejected fire-and-forget task was lost (#1394).
- `createVmxStore` delivers no further notification after `dispose()`, even
  inside a flush already in progress. Before, a listener that disposed the
  store let the listeners copied for that flush run after it (#1572).
- `useVm(vm)` renders a component once on a quiet mount and once per quiet
  VM switch. Before, it rendered twice in each case, because the hook
  forced a re-render at subscribe. A VM mutation between render and
  subscription still shows, and a message from another VM on the same hub
  in that interval still causes no render (#1661).
- The sender tracker's TSDoc and README §3 now say that a whole-VM `useVm` render
  creates the hub's message counter and its subscription. A render that never
  commits leaves at most one such subscription per hub, and the next whole-VM
  mount and unmount on that hub releases it. A test pins this bound (#2301).
- `LICENSE` is again the canonical Apache-2.0 text, a byte copy of the
  repository root file. The published 0.1.1 tarball began `LICENSE` with a
  shell startup error line; this version does not (#1815).
- `useVmChildren` checks a hub message against a set of the children in the last
  committed render, not a scan of the whole list, and it records that set after
  commit. Before, the selector wrote the list during render, so a render that
  React discarded could change which children the check saw (#2313). The hook's
  return value is unchanged.

## [0.1.2] - 2026-10-21

### Fixed

- `useVm` re-renders for every hub message the VM sends: property, lifecycle
  status, collection, and tree-structure changes, as "whole-VM invalidation"
  promises. Before, it reacted only to property changes, so a component
  rendering `vm.status`, or a `children.length` selector after `addChild`,
  stayed stale.
- `useCommand` re-reads `canExecute` when the command's `canExecuteChanged`
  stream completes, so a disposed `AsyncRelayCommand` renders as disabled.
- `shallowEqual` compares only plain objects by their keys. A `Date`, `Map`,
  `Set`, or class instance now compares by identity; before, two different
  instances compared equal and a selector returning them never re-rendered.
- `createVmxStore` advances its snapshot on every hub message, not only the
  first one of a synchronous drain, so a render between two messages of the
  same drain cannot miss the second change (#638).

## [0.1.1] - 2026-10-16

First version published to npm. It also contains everything listed under
0.1.0, which was a source-only release.

### Fixed

- The README's conditional-VM example reads `live.model.title`; it read
  `live.title`, which a `ComponentVMOf` does not have. Its store and
  conditional-VM examples are now checked against the executed React recipe
  by `make docs-check` (#347).
- `useDerivedProperty` renders a delayed first value as soon as it arrives
  instead of `undefined` until a second, different value. It observes the core's
  internal first-value seam, so the `@thekaveh/vmx` peer minimum rises to
  3.24.1 (#415).

## [0.1.0] - source version of 2026-08-10, not tagged

### Added

- Initial official React 18/19 adapter with shared selector stores and focused
  VM, command, derived-property, async-resource, observable-list, and VM
  collection hooks.
- StrictMode-safe subscription ownership, cached monotonic snapshots,
  render-to-subscribe catch-up, synchronous-drain coalescing, SSR/hydration
  support, and shallow equality.
- Package, flagship migration, consumer-pilot, and release verification
  contracts.
