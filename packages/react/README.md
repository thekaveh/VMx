# @thekaveh/vmx-react

Official React 18 and React 19 bindings for
[`@thekaveh/vmx`](https://www.npmjs.com/package/@thekaveh/vmx). The package
keeps React out of VMx core and adapts VMx hubs, commands, derived values, and
collections to React's external-store contract.

## 1. Install

```bash
npm install @thekaveh/vmx @thekaveh/vmx-react react rxjs use-sync-external-store
```

Releases are published to
[npm](https://www.npmjs.com/package/@thekaveh/vmx-react) from `react-v*` tags
on `main`, with provenance. npm serves 0.1.1, which requires `@thekaveh/vmx`
`^3.24.1`. This source tree is the unpublished 0.2.0 line. Some APIs in this
README, for example `useCommand(command, { onError })`, are not in 0.1.1. To
use the source line, follow §1.1.

Compatibility for 0.2.0 and later 0.2.x releases:

| Dependency | Supported range |
| --- | --- |
| `@thekaveh/vmx` | `^3.31.0` |
| React | `^18.3.1` or `^19.0.0` |
| RxJS | `^7.8.0` |
| `use-sync-external-store` | `^1.6.0` |
| Node.js | `>=20.5.0` |

The adapter follows independent SemVer. A core change only requires an adapter
release when it changes the adapter's supported API or compatibility range.

### 1.1 Unreleased source

To try an unreleased source line, build core and this adapter from a VMx
checkout cloned beside your project, then install the packed tarballs. Do not
link the live adapter directory: its React dev dependency can conflict with a
React 18 consumer. A tarball matches the public package payload.

```bash
npm --prefix ../VMx/langs/typescript ci
npm --prefix ../VMx/langs/typescript run build
npm --prefix ../VMx/packages/react ci
npm --prefix ../VMx/packages/react run build
rm -rf /tmp/vmx-packs && mkdir -p /tmp/vmx-packs
npm pack ../VMx/langs/typescript --pack-destination /tmp/vmx-packs
npm pack ../VMx/packages/react --pack-destination /tmp/vmx-packs
npm install /tmp/vmx-packs/thekaveh-vmx-[0-9]*.tgz \
  /tmp/vmx-packs/thekaveh-vmx-react-[0-9]*.tgz \
  react rxjs use-sync-external-store
npm ls react   # expect one React version
```

See [Installation](https://thekaveh.github.io/VMx/installation/) for the other flavors.

## 2. Shared selector store

Create one store for the hub at the application composition root, pass it
through your own context, and select only what each component renders. The
package adds no context provider and no typed context helper. The store is
plain state that you own, so your own `createContext<VmxStore>()` gives the
types you need. Decided in #672; a second adapter that needs a shared helper
reopens the decision:

<!-- checked-snippet: examples/typescript/react/notes-showcase/tests/recipes/reactRecipe.test.tsx#react-store -->

```tsx
import { createVmxStore, shallowEqual, useVmx } from "@thekaveh/vmx-react";

const store = createVmxStore(app.hub);

function Summary() {
  const summary = useVmx(
    store,
    () => ({ title: app.model.title, busy: app.busy }),
    shallowEqual,
  );
  return <p>{summary.title}{summary.busy ? "…" : ""}</p>;
}
```

`createVmxStore` exposes stable `subscribe`, `getSnapshot`, and
`getServerSnapshot` functions. It connects on the first listener, disconnects
on the last, and schedules one React invalidation for a synchronous VMx hub
drain. Reconnection advances the cached revision so React's post-subscribe
check catches mutations made while disconnected or between render and commit.
`useVmx` uses `Object.is` by default; `shallowEqual` compares arrays and plain
objects one level deep. Call `store.dispose()` when the owning application scope
is permanently destroyed.

Build the view-models on `RxDispatcher.default()`; see
[Choose A Dispatcher](https://github.com/thekaveh/VMx/blob/main/docs/content/integration/react.md#988-choose-a-dispatcher).

## 3. Focused hooks

```tsx
const vm = useVm(noteVm);                         // whole-VM invalidation
const title = useVm(noteVm, current => current.model.title);
const save = useCommand(noteVm.saveCommand);      // canExecute + blockedReason + stable execute
const del = useParameterizedCommand(deleteNoteCommand, note);
const kids = useVmChildren(folderNode);           // HierarchicalVM children snapshot
const rows = useVmCollection(notes);              // IVmCollection snapshot
const lines = useObservableList(consoleVm.lines); // ObservableList snapshot
const points = useObservableList(chart.points, { schedule: "frame" }); // at most one render per frame
const open = useObservableState(section, (s) => s.isExpandedChanged, (s) => s.isExpanded); // hub-less state
const total = useDerivedProperty(summary.total);  // undefined until seeded
const resource = useAsyncResource(screen.data);   // discriminated async state
const form = useFormVm(noteForm, store);          // FormVM: model, isDirty, errors, approveError
```

`useFormVm(form, store)` binds a `FormVM` and returns its `model`, `snapshot`,
`isDirty`, `isValid`, `errors`, and `approveError`. The `store` must wrap the
hub the form was built with, because a form built without `hub` publishes to
the null hub. `approveError` holds the last failure of `approveCommand`; a
failed `approveAsync()` rejects to its caller instead. A `null` form returns
`null` and subscribes to nothing.

Collection snapshots retain the same array identity while quiet and preserve
the identity/order of VM items across add, remove, replace, reset, batch, and
move events.

`useObservableState(source, changed, read, equality?)` binds a VMx object that
has no hub. It subscribes once per source to `changed(source)` and re-renders
when `read(source)` differs. It binds `DiscriminatorVM`, `ExpandableState`,
`FilteredCompositeVM`, `TreeSelection` and `PagedComposition`. `SearchableState`
has no getter for its filtered array, so forward it through the owning VM.
`useObservableList` also takes the key views of `ObservableDictionary`.

`useCommand` subscribes to `canExecuteChanged`; consumers do not need a global
polling render to refresh buttons. An `AsyncRelayCommand` sends a rejected task
to its `errors` channel, because `execute()` returns before the task settles.
Pass `useCommand(command, { onError })` to receive each failure while the
component is mounted. The hook unsubscribes on unmount. It also accepts a
command without `errors`, such as `RelayCommand`. `blockedReason` is the
command's reason text or `null`; show it as a tooltip on a disabled control.

`useParameterizedCommand(command, parameter, options?)` binds an
`ICommandOf<T>`. `canExecute` re-reads `canExecute(parameter)` on
`canExecuteChanged` and whenever `parameter` changes. `blockedReason` re-reads
`blockedReason(parameter)` the same way. `execute()` runs the command with
`parameter`. `options.onError` behaves as it does for `useCommand`.
Core `RelayCommandOf` has no `errors` channel: its `execute` throws, so handle
that error at the call site. `onError` applies only to a custom command that
exposes `errors`.
The parameter is a separate argument, so `useCommand` keeps its signature. A
new parameter reference also gives a new `execute` callback.

`useVmChildren(node)` returns a snapshot of a `HierarchicalVM`'s children. It
refreshes on these events:

- add, and reparent into the node;
- remove from the node;
- reparent away, when a child moves to another parent;
- `invalidateChildren()` on the node.

The core publishes a reparent only from the new parent (spec 18 §7). The old
parent publishes nothing, so the hook also watches the moved child's `Parent`
change. That change reaches the node only when its children publish on the
node's hub, which is the case when the nodes share one hub.

Do not select `node.children` directly with `shallowEqual`. The core mutates
that cached array in place, so the selector returns the same reference after
an add or remove and React does not re-render. If you need the store directly
instead of the hook, copy the list:

```tsx
const children = useVmx(store, () => [...node.children], shallowEqual);
```

`useVm` also re-renders a component bound to a `ForwardingComponentVM` or
`ForwardingCompositeVM`: it matches messages from the VM that the decorator's
`wrappedBase` chain reaches. A `ForwardingCompositeVM` needs an
`@thekaveh/vmx` release that contains ADR-0213; 3.30.0 does not.

Whole-VM `useVm(vm)` reads a per-hub message counter during render. The first
such render on a hub creates the counter and its hub subscription. When that
render never commits, for example because an error boundary catches a later
throw, the counter stays subscribed. There is at most one such counter per
hub. The next whole-VM `useVm` that mounts and unmounts on that hub releases
it, and it goes away with the hub.

`useDerivedProperty` renders `undefined` until the property's first value and
renders that value as soon as it arrives, including from a source that first
emits after mount.

## 4. Conditional VMs and the Rules of Hooks

Do not call a hook conditionally. A hook may take `null`: `useVm`,
`useObservableState` and `useFormVm` then return `null` without calling a
selector or subscribing, and `useObservableList` and `useVmCollection` return
an empty array. When an optional VM owns a subtree, mount a child component
that owns one unconditional hook call:

<!-- checked-snippet: examples/typescript/react/notes-showcase/tests/recipes/reactRecipe.test.tsx#react-optional-vm -->

```tsx
function MaybeEditor({ vm }: { vm: EditorVM | null }) {
  return vm === null ? <EmptyEditor /> : <BoundEditor vm={vm} />;
}
function BoundEditor({ vm }: { vm: EditorVM }) {
  const live = useVm(vm);
  return <Editor title={live.model.title} />;
}
```

This is safe when the selected VM appears, disappears, or changes identity and
under React StrictMode's development mount/unmount/remount cycle.

## 5. SSR, hydration, and list virtualization

Create a store per server request; never share a mutable store across requests.
Render and hydrate with the same VM snapshot. `getServerSnapshot` is stable and
the store does not connect to the hub during server rendering. Dispose the
client store with the application root.

Virtualized lists should use `useVmCollection` or `useObservableList` once at
the list boundary, use stable VM/model keys, and pass item identity into rows.
Do not create one full-list subscription per row. Bind a row's mutable VM with
`useVm` inside the row component when row-local updates are required.

A list that changes once per message or tick can pass `{ schedule: "frame" }` to
`useObservableList` or `useVmCollection`. The hook then renders at most once per
animation frame and reads the current list, so no item is lost. Without
`requestAnimationFrame` (server rendering, some tests) it renders after each
change.

## 6. Development

The contract suite covers selector render counts, render-to-subscribe mutation
catch-up, VMx hub batches, StrictMode subscription lifetime, SSR/hydration,
conditional VMs, commands, derived and async state, and collection identity. CI
repeats it on React 18 and React 19.

See [`CONTRIBUTING.md`](https://github.com/thekaveh/VMx/blob/main/CONTRIBUTING.md) for build and test commands and
[`RELEASING.md`](https://github.com/thekaveh/VMx/blob/main/packages/react/RELEASING.md) for the release runbook.
