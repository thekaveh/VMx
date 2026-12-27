# 9.8. React Integration

`@thekaveh/vmx-react` is the official React 18 and React 19 adapter for
`@thekaveh/vmx`. It keeps React out of the language-neutral core while giving
applications a StrictMode-safe, server-rendering-safe external-store boundary.
Version 0.1.1 is published on npm.

## 9.8.1. Reactivity Primitive

The adapter uses React's `useSyncExternalStore` contract. A `VmxStore` owns one
lazy subscription to a VMx hub, exposes stable subscribe and cached monotonic
snapshot functions, and coalesces one synchronous hub drain into one React
invalidation. Subscribe-time catch-up closes mutations made while disconnected
or between render and commit. `useVmx` applies a selector with `Object.is` by
default or an explicit equality function such as `shallowEqual`.

## 9.8.2. Mapping

| React binding                           | VMx source                                                                                                                                                      |
| --------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `createVmxStore` / `useVmx`             | one shared `IMessageHub` selector boundary                                                                                                                      |
| `useVm`                                 | every hub message sent by one VM, or by the VM a forwarding decorator wraps (needs 0.2.0; 0.1.1 re-renders on property changes only)                            |
| `useCommand`                            | `ICommand.canExecuteChanged`, the blocked reason, stable execution, and an optional `errors` hook (needs 0.2.0)                                                 |
| `useParameterizedCommand`               | `canExecuteChanged` and the blocked reason for the parameter, an `execute` that changes when the parameter changes, and an optional `errors` hook (needs 0.2.0) |
| `useVmChildren`                         | `HierarchicalVM` children snapshot, refreshed on add, remove, and reparent (needs 0.2.0)                                                                        |
| `useObservableList` / `useVmCollection` | identity-preserving collection snapshots                                                                                                                        |
| `useObservableState`                    | change stream of a hub-less VMx object, with its read value (needs 0.2.0)                                                                                       |
| `useFormVm`                             | `FormVM` model, snapshot, dirty and validity state, validation errors and the last `approveCommand` failure; the store must wrap the form's hub (needs 0.2.0)   |
| `useDerivedProperty`                    | first and later derived values; unseeded state                                                                                                                  |
| `useAsyncResource`                      | discriminated async-resource state                                                                                                                              |

Text marked *needs 0.2.0* describes the unreleased `@thekaveh/vmx-react` 0.2.0
source line. npm serves 0.1.1, so that text does not apply to the published
package.

## 9.8.3. Install And Create The Shared Store

```bash
npm install @thekaveh/vmx @thekaveh/vmx-react react rxjs use-sync-external-store
```

To start a new Vite app, use the React starter template in
[`starters/react-vite/`](../../../starters/react-vite/). It was verified against
`@thekaveh/vmx-react` 0.1.1 and `@thekaveh/vmx` 3.30.0 from npm, with React 19.
From a VMx checkout, run
`python3 tools/create-starter.py --channel react-vite`. The command installs
the exact versions and checks for one React copy. It then builds the app and
drives it in headless Chromium.

To use an unreleased source line, follow the
[pack-then-install source procedure](../installation.md);
do not link a live adapter checkout into a React 18 application. Apps moving
from local binding hooks or an older VMx line can follow
[Upgrading TypeScript and React Consumers](../getting-started/upgrading-typescript.md). The snippets
on this page use `app`, `noteVm`, `workspace`, `screen`, `deleteNoteCommand`,
`note`, `folderNode`, `EditorVM`, `Editor`, and `EmptyEditor` for your
application's own objects and components. Create one store at the application
composition root. The checked code on this page is tested with React 19.2.8, the
locked version in `examples/typescript/react/notes-showcase`:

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

Call `store.dispose()` only when the owning application scope is permanently
destroyed. React mount cleanup is managed by the hooks.

## 9.8.4. Focused Bindings And Conditional VMs

Use the narrowest binding that represents what the component renders:

<!-- checked-snippet: examples/typescript/react/notes-showcase/tests/recipes/reactRecipe.test.tsx#react-focused-bindings -->

```tsx
const title = useVm(noteVm, vm => vm.model.title);
const save = useCommand(noteVm.saveCommand);
const notes = useVmCollection(workspace.notes);
const total = useDerivedProperty(workspace.total);
const resource = useAsyncResource(screen.data);
```

`useCommand` accepts an `ICommand` separately from its owning VM. Invoke the
stable callback returned by the binding; the equivalent direct VMx intent is
`saveCommand.execute()`.

`execute()` of an `AsyncRelayCommand` returns before its task settles, so a
rejected task goes to the command's `errors` channel, not to the caller. Pass
`onError` (needs 0.2.0) to observe each failure while the component is
mounted:

<!-- checked-snippet: examples/typescript/react/notes-showcase/tests/recipes/reactRecipe.test.tsx#react-command-errors -->

```tsx
const save = useCommand(noteVm.saveCommand, {
  onError: (error) => showToast(`Save failed: ${String(error)}`),
});
```

The `onError` option needs 0.2.0. The hook subscribes to `errors` only when the
command has that channel and an
`onError` is given, and it unsubscribes on unmount. A command with no `errors`
channel, such as `RelayCommand`, binds as before. The hook always calls the
latest `onError`, so the function does not need to be memoized.

`useParameterizedCommand` binds a parameterized command to the parameter it runs
with, and `useVmChildren` returns a snapshot of a `HierarchicalVM`'s children. Both hooks
need 0.2.0:

<!-- checked-snippet: examples/typescript/react/notes-showcase/tests/recipes/reactRecipe.test.tsx#react-parameterized-children -->

```tsx
const del = useParameterizedCommand(deleteNoteCommand, note);
const kids = useVmChildren(folderNode);
```

A new parameter reference gives a new `execute` callback. Core `RelayCommandOf`
has no `errors` channel: its `execute` throws, so handle that error at the call
site. `onError` applies only to a custom command that exposes `errors`.

`useVm` also re-renders a component bound to a forwarding decorator (needs
0.2.0). The
wrapped VM sends every hub message the decorator causes, so the hook matches
the senders that the decorator's `wrappedBase` chain reaches (ADR-0213).
`ForwardingComponentVM` works with every supported `@thekaveh/vmx`.
`ForwardingCompositeVM` needs `@thekaveh/vmx` 3.31.0, not yet on npm; 3.30.0
does not contain ADR-0213.

`useDerivedProperty` returns `undefined` until the property holds a value and
renders the first value as soon as a delayed source emits it. A
`DerivedProperty` stores its first value without a `valueChanged` emission
(DPROP-009), so the hook observes an internal `@thekaveh/vmx` seam that signals
the first value and every later change; it requires `@thekaveh/vmx` 3.24.1 or
later. The hook never subscribes to the property's sources, and unmounting
releases only its own listener; the property's owner disposes it.

<!-- checked-snippet: examples/typescript/react/notes-showcase/tests/recipes/reactRecipe.test.tsx#react-derived-property -->

```tsx
const total$ = new Subject<number>();
const total = new DerivedProperty(total$);

function Total() {
  const value = useDerivedProperty(total);
  return <span>{value === undefined ? "Loading…" : value}</span>;
}
// Renders "Loading…" until total$.next(42), then "42".
```

A source that emits `undefined` as its value renders the same as an unseeded
property.

Do not call a hook conditionally. A hook may take `null`: `useVm`,
`useObservableState` and `useFormVm` then return `null` without calling a
selector or subscribing, and `useObservableList` and `useVmCollection` return an
empty array. When a VM is optional, mount a child which owns one unconditional
binding:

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

`useFormVm(form, store)` binds a `FormVM`. The store must wrap the hub the form
was built with; the hook adds the approve and validation signals, which the hub
does not carry (spec/20 §8). `approveError` holds the last failure of
`approveCommand`.

<!-- checked-snippet: examples/typescript/react/notes-showcase/tests/recipes/reactRecipe.test.tsx#react-form -->

```tsx
function NoteForm({ form }: { form: FormVM<Titled> }) {
  const state = useFormVm(form, store);
  const save = useCommand(form.approveCommand);
  return (
    <div>
      <input
        value={state.model.title}
        onChange={(event) => form.setModel({ title: event.target.value })}
      />
      {state.isDirty ? <span>unsaved</span> : null}
      {state.approveError === undefined ? null : <p role="alert">Save failed</p>}
      <button disabled={!save.canExecute} onClick={save.execute}>Save</button>
    </div>
  );
}
```

## 9.8.5. StrictMode, SSR, Hydration, And Virtualization

The store connects on the first listener and disconnects on the last, including
React StrictMode's development remount. Create a store per server request,
render and hydrate from the same VM snapshot, and never share mutable server
stores between requests. `getServerSnapshot` does not subscribe during server
rendering.

Virtualized lists should bind once with `useVmCollection` or
`useObservableList`, use stable model keys, and pass item identities into rows.
Rows that display mutable VM state may call `useVm` locally.

A list that changes once per message or tick can pass `{ schedule: "frame" }` to
`useObservableList` or `useVmCollection`. The hook then renders at most once per
animation frame and reads the current list, so no item is lost. Without
`requestAnimationFrame` (server rendering, some tests) it renders after each
change.

## 9.8.6. Flagship And Release Policy

[`examples/typescript/react/notes-showcase/`](../../../examples/typescript/react/notes-showcase/)
is the Notes Workspace React 19 flagship. It consumes the official package
while keeping only application-specific browser adapters in the example.

The adapter follows independent SemVer under `react-v*` tags. Core releases do
not force adapter releases unless its public API or compatibility range changes.
See [`packages/react/RELEASING.md`](../../../packages/react/RELEASING.md).

## 9.8.7. Serialize Portal Dialog Requests

Keep portal overlay state in an external observable store just like VM state,
but do not model it as one replaceable request slot. The flagship
`ReactDialogService` retains one active request and a FIFO queue. Each modal
resolver settles only its own promise and publishes the next request (or `null`)
to `useSyncExternalStore`. Explicit close uses the operation's neutral result
(`false`, `null`, or completion) and advances the same queue.

This is the queueing policy permitted by DIA-006. It prevents a second confirm,
file picker, or notification from replacing the active request and leaving the
first caller pending forever. See
[`ReactDialogService.tsx`](../../../examples/typescript/react/notes-showcase/src/views/adapter/ReactDialogService.tsx)
and its two-call settlement tests.

A queue fits while no open dialog asks for another dialog and waits for it. The
flagship's confirm, notify and save dialogs never do. When an open dialog can ask
for a confirmation and wait for the answer, use a stack. A queue would hold that
confirmation behind the dialog that waits for it, and neither one would settle.

`@thekaveh/vmx-react` ships no modal host
([ADR-0458](../../../spec/ADRs/0458-react-modal-hosts-stay-application-code.md)).
The stack below can back the `present` method of an `IModalDialogService`. It draws
the newest modal on top and keeps the others mounted and inert. It removes a modal
inside `dismiss`, through `ModalVM.dismissed`, which needs `@thekaveh/vmx` 3.31.0,
not yet on npm:

<!-- checked-snippet: examples/typescript/react/notes-showcase/tests/recipes/modalStackRecipe.test.tsx#react-modal-stack -->

```tsx
// App code, not a VMx type. The newest open modal is on top.
type Entry = { readonly key: number; readonly modal: ModalVM<unknown> };

class ModalStack {
  #open: readonly Entry[] = [];
  #nextKey = 0;
  #disposed = false;
  readonly #listeners = new Set<() => void>();

  present<T>(modal: ModalVM<T>): Promise<T> {
    if (this.#disposed) modal.dismiss(modal.cancellationResult); // Nothing draws it.
    // A dismissed modal keeps its result. An open modal gets no second layer.
    if (modal.isDismissed || this.#open.some((entry) => entry.modal === modal)) {
      return modal.completion;
    }
    const entry: Entry = { key: this.#nextKey++, modal };
    // `dismissed` emits inside dismiss(), so the next render no longer lists the modal.
    modal.dismissed.subscribe(() => this.#set(this.#open.filter((other) => other !== entry)));
    this.#set([...this.#open, entry]);
    return modal.completion;
  }

  /** Cancels the open modals, newest first, so that no caller waits forever. */
  dispose(): void {
    this.#disposed = true;
    for (const { modal } of [...this.#open].reverse()) modal.dismiss(modal.cancellationResult);
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  readonly getSnapshot = (): readonly Entry[] => this.#open;

  #set(next: readonly Entry[]): void {
    this.#open = next;
    this.#listeners.forEach((listener) => listener());
  }
}

/** Draws the page and, above it, the open modals. Only the top layer takes input. */
function ModalLayer(props: {
  readonly stack: ModalStack;
  readonly children: ReactNode;
  readonly render: (modal: ModalVM<unknown>, topmost: boolean) => ReactNode;
}): JSX.Element {
  const { stack, children, render } = props;
  const open = useSyncExternalStore(stack.subscribe, stack.getSnapshot, stack.getSnapshot);
  const top = open.length - 1;
  return (
    <>
      <div inert={open.length > 0}>{children}</div>
      {open.map(({ key, modal }, index) => (
        // A lower modal stays mounted, so it keeps its state.
        <div key={key} inert={index < top}>
          {render(modal, index === top)}
        </div>
      ))}
    </>
  );
}
```

- **One owner.** Create the stack in the composition root and dispose it there.
  Disposal cancels the open modals. Do not dispose it in the cleanup of an effect: in
  development, StrictMode runs that cleanup right after the first mount.
- **One stack.** Present the confirmation through the stack that holds the dialog that
  asks. With a second host, neither host knows which dialog is on top.
- **The dialog element.** `render` finds the view-model of a modal, for example in a
  `Map`, and returns its dialog element with `role="dialog"`, `aria-modal="true"` and a
  name.
- **Escape.** Listen on the dialog element, or only when `topmost` is `true`. The
  flagship's `ModalShell` listens on `document`, so two open shells would both close.
- **Focus.** Focus the dialog when it opens. Read `document.activeElement` in
  `present`, and focus that element again in the cleanup of a `useEffect`. The cleanup
  of a `useLayoutEffect` runs too early: the layer below is still inert.
- **React 18.** It ignores a Boolean `inert`. Pass `""` for true and `undefined` for
  false there.

## 9.8.8. Choose A Dispatcher

Build the view-models of a browser React app on `RxDispatcher.default()`, the
TypeScript default of spec chapter 11 §2. Its foreground is `queueScheduler`:
foreground work runs inline on the browser's single JavaScript thread, so the
app needs no foreground adapter. Its background is `asyncScheduler`: a
view-model built with background construction runs its construct and destruct
work on a later macrotask, so the browser can paint in between.

`RxDispatcher.immediate()` differs only in that background work also runs
inline. Use it in unit tests that must observe the result synchronously. A
microtask foreground (`asapScheduler`) is not recommended: it moves each
foreground delivery, such as a composite's selection, after the event handler
that caused it. With any dispatcher, do not change view-models during a render.
