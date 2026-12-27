# 9.1. Integration Recipes

These framework-specific recipes show how VMx state and commands cross a host
framework's binding, lifecycle, and dispatcher boundaries.

## 9.1.1. What The Recipes Cover

Each recipe summarizes the same adapter problem:

- bridge VMx property-change events into the host framework's reactivity model
- route host actions back into `RelayCommand` or related command surfaces
- keep collection updates and dispatcher marshalling inside the adapter boundary

## 9.1.2. Current Recipes

### 9.1.2.1. C\#

- [Avalonia](avalonia.md)
- [WPF](wpf.md)
- [MAUI](maui.md)

### 9.1.2.2. Python

- [Textual](textual.md)
- [NiceGUI](nicegui.md)
- [tkinter](tkinter.md)

### 9.1.2.3. TypeScript

- [React](react.md)
- [Vue 3](vue.md), with the `@thekaveh/vmx-vue` package
- [Svelte](svelte.md)
- [SolidJS](solid.md)
- [XState workflows](xstate.md)

Angular has no recipe page. Angular code can subscribe to the RxJS observables
that VMx exposes: `vm.hub.messages`, a VM's `propertyChanged`,
`whenPropertyChanged` and `subscribeValue`. Release each subscription when the
component is destroyed, for example with Angular's `takeUntilDestroyed`.
[ADR-0380](../../../spec/ADRs/0380-no-angular-adapter-package-or-recipe.md)
records why VMx ships no Angular package or recipe.

### 9.1.2.4. Swift

- [SwiftUI](swiftui.md)

### 9.1.2.5. Rust

Rust has no recipe page. The Ratatui terminal Notes Workspace in
[Worked Examples](#917-worked-examples) is the Rust host reference.

## 9.1.3. Imperative Engine And Uniform Bridge

Imperative engines do not need a render loop to poll VM state. Subscribe to the
selected value once, update the engine only when it changes, and let the host
adapter own the returned handle:

<!-- checked-snippet: langs/typescript/tests/unit/imperativeBridgeRecipe.test.ts#imperative-bridge -->

```typescript
const exposureSubscription = subscribeValue(
  cameraVm,
  vm => vm.model.exposure,
  exposure => { material.uniforms.exposure.value = exposure; },
  { fireImmediately: true },
);
```

Dispose the bridge with the adapter that owns `material`:

<!-- checked-snippet: langs/typescript/tests/unit/imperativeBridgeRecipe.test.ts#imperative-bridge-dispose -->

```typescript
exposureSubscription.unsubscribe();
```

The callbacks behave as follows:

- **Initial delivery.** VMx invokes the immediate callback synchronously,
  before it attaches the hub subscription. The callback receives the selected
  value as both current and previous. During adapter setup, this sets the
  uniform before the adapter starts its first frame.
- **Later deliveries.** VMx reevaluates the selector after any property message
  from this fixed `cameraVm`. The callback receives the changed current value
  and the prior selected value.
- **Equality.** `Object.is` suppresses unchanged selections by default. The
  `equality` option supplies a domain-specific comparison.

The bridge is change-driven rather than frame-polled, so the renderer does no
selector work on quiet frames. Hub batches still deliver every property
message, but repeated deliveries that all see the same final exposure snapshot
collapse through equality. Initial setup failures propagate before attachment;
delivery failures use the hub's isolated subscriber-error path.

This recipe observes one fixed VM. For collection-member
discovery and dynamic fan-in, use `AggregateChangeStream` (ADR-0098).

For a game's per-tick view layer with thousands of entities, see
[A Game View Layer On VMx](game-view-layer.md).

### 9.1.3.1. 3D Scenes And Renderers

VMx ships no 3D scene package
([ADR-0459](../../../spec/ADRs/0459-no-3d-scene-package.md)). A 3D host builds
its scene view-models from the shipped primitives and keeps this boundary:

- **View-models hold authored and chosen state:** keys, names, kinds, parents
  and sibling order, local transforms, the visible, locked and selectable
  flags, asset keys, the selection and the active tool.
- **The renderer holds what it can compute again:** world transforms, bounds,
  culling, evaluated geometry and loaded GPU resources.
- **Per-frame data stays in the host.** Pointer rays, hover candidates,
  interpolated transforms and camera motion never go through the hub. A
  renderer reads view-model state only after the update that changed it has
  returned.
- **Host answers arrive as plain data.** A pick result reaches a view-model as
  an entity key, or none, through an ordinary command. A measured viewport size
  arrives as a number. Never pass a renderer object. A key can be stale, so
  ignore one that the view-model no longer holds.
- **Removing a node.** A hierarchy node does not own its children (spec 18 §3).
  Detach it with `removeChild`, then dispose it and its descendants with
  [Disposing A Subtree](../primitives/viewmodel-families/hierarchical-family.md#6274-disposing-a-subtree).

When a view-model asks the host for a pick, make the host's answer the loader
of an `AsyncResourceVM` and call `refresh()` for each pick. `load()` starts only
the first one. `refresh()` starts from any state, and a late answer to an older
pick changes nothing (spec 23 §6).

## 9.1.4. Republished Models Keep Their Reference

`republishModel()` announces a model that was mutated in place. The announced
value is the same object that a binding already holds. A host primitive that
skips same-reference updates does not re-render, so each recipe forces the
update; the recipe page states its mechanism. Replacement objects and scalar
values update the same way.

## 9.1.5. Connection State

`AsyncResourceVM` models one value the UI requests and waits for. A long-lived
connection that drops and re-establishes itself, such as a frame stream, a
socket, or a server subscription, has a different shape: nothing requests it,
it can retry many times, and it ends. Model its state as a `ComponentVMOf` over
an immutable value with three states, and pass every report through one
function that enforces the rules:

- Connected and Reconnecting can follow each other any number of times.
  Reconnecting carries the reason the transport gave.
- Disconnected is terminal. Once the feed reaches it, later reports are ignored.
- A report equal to the current state publishes nothing, so a retry loop does
  not make the published state flicker at backoff frequency. A changed reason is
  a new state and publishes once.

<!-- checked-snippet: langs/python/tests/unit/state/test_connection_state_recipe.py#connection-state -->

```python
class Feed(Enum):
    CONNECTED = "connected"
    RECONNECTING = "reconnecting"
    DISCONNECTED = "disconnected"


@dataclass(frozen=True)
class FeedState:
    status: Feed
    reason: str | None = None


def advance(current: FeedState, reported: FeedState) -> FeedState:
    """Disconnected is terminal: no later report moves the feed out of it."""
    return current if current.status is Feed.DISCONNECTED else reported
```

The transport adapter reports each event through `advance`, and the view binds
to the VM's `model`:

<!-- checked-snippet: langs/python/tests/unit/state/test_connection_state_recipe.py#connection-state-retries -->

```python
def report(state: FeedState) -> None:
    feed.model = advance(feed.model, state)

for _attempt in range(5):
    report(FeedState(Feed.RECONNECTING, "server restarting"))
# Equal frozen dataclasses compare equal, so only the first retry publishes.
```

The suppression comes from `ComponentVMOf`, which publishes nothing when the
new model equals the current one. Python compares with `==`, C# with
`EqualityComparer<M>.Default`, Swift with `==` for an `Equatable` model, and
Rust with `PartialEq`, so a frozen dataclass, `record`, `Equatable` struct, or
`PartialEq` enum works as shown. TypeScript compares with `===`, so a fresh
object for every retry would publish every time. Its `advance` keeps the
current instance when the status and reason are unchanged:

<!-- checked-snippet: langs/typescript/tests/unit/connectionStateRecipe.test.ts#connection-state -->

```typescript
type FeedState =
  | { readonly status: "connected" }
  | { readonly status: "reconnecting"; readonly reason: string }
  | { readonly status: "disconnected"; readonly reason?: string };

const reasonOf = (state: FeedState) => ("reason" in state ? state.reason : undefined);

function advance(current: FeedState, reported: FeedState): FeedState {
  // Disconnected is terminal: no later report moves the feed out of it.
  if (current.status === "disconnected") return current;
  // ComponentVMOf compares models with ===, so a fresh but equal object would
  // publish again. Keep the current instance when nothing changed.
  const unchanged = reported.status === current.status && reasonOf(reported) === reasonOf(current);
  return unchanged ? current : reported;
}
```

The recipe runs as
`langs/python/tests/unit/state/test_connection_state_recipe.py` and
`langs/typescript/tests/unit/connectionStateRecipe.test.ts`. Both drive five
retries with one reason, a changed reason, and a reconnect after Disconnected,
and count the hub's `PropertyChangedMessage`s for `model`.

Use `AsyncResourceVM` when the UI asks for a value and may reload or cancel it.
Use this recipe when a transport pushes a connection's state over time. The
stream that produces the reports, retry backoff, and offline presentation stay
outside it.

## 9.1.6. JavaScript Signals Posture

VMx keeps RxJS as its TypeScript reactive primitive and ships no Signals
polyfill, helper, or subpath while the TC39 Signals proposal is below Stage 2.
[ADR-0101](../../../spec/ADRs/0101-hold-rx-and-gate-tc39-signals-interop.md)
lists the gates for reconsidering Signals interop; until then, use hub
messages, VM-local streams, `DerivedProperty`, and `subscribeValue`.

## 9.1.7. Worked Examples

- Avalonia Notes Workspace:
  [examples/csharp/avalonia/NotesShowcase/README.md](../../../examples/csharp/avalonia/NotesShowcase/README.md)
- Textual Notes Workspace:
  [examples/python/textual/notes_showcase/README.md](../../../examples/python/textual/notes_showcase/README.md)
- React Notes Workspace:
  [examples/typescript/react/notes-showcase/README.md](../../../examples/typescript/react/notes-showcase/README.md)
- Swift Notes Workspace:
  [examples/swift/notes-showcase/README.md](../../../examples/swift/notes-showcase/README.md)
- NiceGUI Notes Workspace:
  [examples/python/nicegui/notes_showcase/README.md](../../../examples/python/nicegui/notes_showcase/README.md)
- Rust Notes Workspace (Ratatui TUI, no recipe page):
  [examples/rust/README.md](../../../examples/rust/README.md)
- WPF TodoApp:
  [examples/csharp/wpf/TodoApp/](../../../examples/csharp/wpf/TodoApp/)
- Tkinter todo app:
  [examples/python/tk/todo_app/](../../../examples/python/tk/todo_app/)

## 9.1.8. How The Recipes Are Checked

A recipe fence preceded by a `<!-- checked-snippet: path -->` or
`<!-- checked-snippet: path#region -->` comment is a copy of code that CI
compiles and runs. `make docs-check` fails when the fence differs from that
file, or from the lines between `docs-snippet:start <region>` and
`docs-snippet:end <region>` in it. Names a fence does not define, such as `vm`
or `app`, stand for the application's own objects; the checked source defines
them before the region.

| Recipe                        | Checked source                                                                                                                                                                                                                                                                                                    | CI job                                                                                                             | What runs                                                                                                                           |
| ----------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------- |
| Vue, Solid, Svelte            | `examples/typescript/integration-recipes/`                                                                                                                                                                                                                                                                        | typescript `examples (notes-showcase)`, Linux                                                                      | Executed on jsdom: initial value, mutation, command, reconnect, cleanup                                                             |
| XState                        | `examples/typescript/integration-recipes/src/xstate/`                                                                                                                                                                                                                                                             | typescript `examples (notes-showcase)`, Linux                                                                      | Executed: delays on a virtual-time scheduler, owned and borrowed actors                                                             |
| React                         | `examples/typescript/react/notes-showcase/tests/recipes/reactRecipe.test.tsx`                                                                                                                                                                                                                                     | typescript `examples (notes-showcase)`, Linux                                                                      | Executed on jsdom; the install command is not checked                                                                               |
| Imperative bridge (this page) | `langs/typescript/tests/unit/imperativeBridgeRecipe.test.ts`                                                                                                                                                                                                                                                      | typescript `build & test`                                                                                          | Executed                                                                                                                            |
| WPF                           | `langs/csharp/tests/VMx.Tests/Integration/BindableVm.cs`, `examples/csharp/wpf/RecipeHostCheck/Program.cs`                                                                                                                                                                                                        | csharp `build & test`; `example + recipe host (WPF / Windows, executed)`                                           | Executed on test schedulers and on a real WPF Dispatcher                                                                            |
| MAUI                          | `BindableVm.cs`, `XamlRecipeTests.cs`                                                                                                                                                                                                                                                                             | csharp `build & test`                                                                                              | Adapter executed; CI has no MAUI host, so the page statement runs against a stand-in page                                           |
| Textual                       | `examples/python/textual/notes_showcase/tests/views/textual_recipe.py`                                                                                                                                                                                                                                            | python `examples (notes-showcase)`                                                                                 | Executed in a headless Textual app                                                                                                  |
| SwiftUI                       | `langs/swift/Tests/VMxTests/SwiftUIRecipeTests.swift`                                                                                                                                                                                                                                                             | swift `build & test`, macOS                                                                                        | Adapter, Save, and the command bridge executed; the view is compile-only and never rendered                                         |
| Avalonia                      | `BindableVm.cs`, `examples/csharp/avalonia/NotesShowcase.Tests/Views/AvaloniaRecipeTests.cs`                                                                                                                                                                                                                      | csharp `examples (notes-showcase)`, Linux                                                                          | Executed with real Avalonia bindings on Avalonia's headless UI thread                                                               |
| Tkinter                       | `examples/python/tk/note_recipe/`                                                                                                                                                                                                                                                                                 | python `examples (console + tk)`, Linux                                                                            | Executed on a real Tk root under Xvfb; `run()` is type-checked, not executed                                                        |
| NiceGUI                       | `examples/python/nicegui/notes_showcase/src/nicegui_notes/`                                                                                                                                                                                                                                                       | python `examples (nicegui)`, Linux                                                                                 | Executed in NiceGUI's user simulation: each bridge, reconnect and deletion, a worker-thread change, host shutdown, and a smoke test |
| Game view layer               | `langs/rust/tests/game_view_layer_recipe.rs`, `langs/typescript/tests/unit/gameViewLayerRecipe.test.ts`, `langs/python/tests/unit/components/test_game_view_layer_recipe.py`, `langs/csharp/tests/VMx.Tests/Integration/GameViewLayerRecipeTests.cs`, `langs/swift/Tests/VMxTests/GameViewLayerRecipeTests.swift` | rust `build & test`; typescript `build & test`; python `build & test`; csharp `build & test`; swift `build & test` | Executed                                                                                                                            |

## 9.1.9. Host Coverage

Three kinds of checks cover the desktop hosts, and they prove different things.
Headless tests run the view-models and adapters without a UI toolkit.
Compilation proves the host code builds for a platform. Only host execution
runs the toolkit's own event loop, so only it can catch a binding, delivery, or
teardown regression in the host.

| Host               | Headless tests                                                                  | Platform compilation                                                                | Host execution                                                                                                                          |
| ------------------ | ------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| Tkinter            | none beyond the VMx Python suite                                                | `compileall tk/todo_app` and `mypy --strict`, python `examples (console + tk)`      | `todo_app.host_check` and `note_recipe` on a real Tk root under Xvfb, same job, Linux                                                   |
| WPF                | `BindableVm` on test schedulers, csharp `build & test`                          | `dotnet build WpfTodoApp.csproj`, `example + recipe host (WPF / Windows, executed)` | `TodoAppHostCheck` and `RecipeHostCheck` on a real STA Dispatcher, same job, `windows-latest`                                           |
| SwiftUI (macOS)    | NotesShowcase VM suites; `SwiftUIRecipeTests` in the VMx Swift suite            | `swift build`, including strict concurrency, swift `examples (notes-showcase)`      | `HostLifecycleTests` hosts a view in an `NSWindow` on macOS 15: appear, worker change delivered on the main thread, disappear; same job |
| Avalonia           | NotesShowcase VM suites; `BindableVm` on test schedulers, csharp `build & test` | `dotnet build NotesShowcase.csproj`, csharp `examples (notes-showcase)`, Linux      | `AvaloniaRecipeTests` on Avalonia's headless platform: real bindings and UI thread, no native window; same job                          |
| iOS, tvOS, watchOS | the same Swift suites, run on macOS                                             | `xcodebuild build` for generic destinations, swift `build (iOS 16)` and siblings    | none: no simulator runs in CI                                                                                                           |

The Tk, WPF, and macOS host checks wait on the host's own idle, dispatcher, or
run-loop signals with a bounded timeout, never on a fixed sleep. The Tk and WPF
checks print every step they checked; the macOS test reports through XCTest.

## 9.1.10. Application Starters

A starter is a small application that runs on a published VMx package. The
generator `tools/create-starter.py` writes it to a new directory outside the
checkout. It installs the exact public version, checks the lockfile and runs
the starter's smoke test. Each starter below passed against its public
registry.

| Starter         | Template                                                          | Verified package                                       | Host                    |
| --------------- | ----------------------------------------------------------------- | ------------------------------------------------------ | ----------------------- |
| TypeScript Node | [`starters/typescript-node/`](../../../starters/typescript-node/) | `@thekaveh/vmx` 3.30.0 from npm                        | Node 22 or later, no UI |
| React and Vite  | [`starters/react-vite/`](../../../starters/react-vite/)           | `@thekaveh/vmx-react` 0.1.1 and `@thekaveh/vmx` 3.30.0 | Headless Chromium       |
| Python console  | [`starters/python-console/`](../../../starters/python-console/)   | `vmx` 3.23.0 from PyPI                                 | CPython 3.10 or later   |
| Swift package   | [`starters/swift-package/`](../../../starters/swift-package/)     | VMx 3.24.0 from the `v3.24.0` tag                      | macOS 13 or later       |

Run `python3 tools/create-starter.py --channel <name>` with the name of the
template directory. C# and Rust get starters after their packages publish.
The generator needs a VMx checkout and `python3`. Without a checkout, install
the package as [Installation](../installation.md) describes and follow the
getting-started page of your flavor.

## 9.1.11. Views That Share One View-Model

Several views can show one view-model at once, such as a list row and a
preview pane. VMx ships no activation lease
([ADR-0376](../../../spec/ADRs/0376-no-activation-lease-api.md)). When the
view-model should run only while some view shows it, count the views in the
host adapter:

<!-- checked-snippet: langs/typescript/tests/unit/activationRecipe.test.ts#activation -->

```typescript
/**
 * Keeps a view-model constructed while at least one view shows it. It
 * destructs only a view-model that it constructed, and it never disposes:
 * the owner does.
 */
class Activation {
  readonly #vm: ComponentVMBase;
  #leases = 0;
  #constructedHere = false;

  constructor(vm: ComponentVMBase) {
    this.#vm = vm;
  }

  /** Call when a view appears. Returns the call for its disappearance. */
  acquire(): () => void {
    if (this.#leases === 0 && !this.#vm.isConstructed) {
      // A failure, or a disposed view-model, throws here: no lease is taken.
      this.#vm.construct();
      this.#constructedHere = true;
    }
    this.#leases += 1;
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.#leases -= 1;
      if (this.#leases > 0 || !this.#constructedHere) return;
      this.#constructedHere = false;
      if (this.#vm.isConstructed) this.#vm.destruct();
    };
  }
}
```

<!-- checked-snippet: langs/typescript/tests/unit/activationRecipe.test.ts#activation-use -->

```typescript
// Two views show one note, for example a list row and a preview pane.
const releaseRow = activation.acquire(); // constructs
const releasePreview = activation.acquire();
releaseRow(); // the preview still shows it: stays constructed
releasePreview(); // the last view left: destructs
const releaseAgain = activation.acquire(); // the view returns: constructs again
```

Call `acquire()` where a view appears (`.onAppear`, `onMounted`, a React
effect) and the returned release where it disappears.

- **The owner disposes.** The counter constructs and destructs; it never
  disposes. Disposal stays with the view-model's owner, as in the owned mode of
  the SwiftUI adapter (§9.12).
- **Owner-constructed view-models stay constructed.** A child that its parent
  constructed is never destructed by a view.
- **Failures reach the host.** A construct failure, or a disposed view-model,
  throws from `acquire()` and takes no lease.
- **Release is idempotent.** A second call of one release does nothing.
- **Commands follow.** Built-in commands such as `reconstructCommand` raise
  `canExecuteChanged` at each construct and destruct.

This recipe runs as `langs/typescript/tests/unit/activationRecipe.test.ts`.

## 9.1.12. Focus Requests

A view-model sometimes needs its host to move focus, for example to the field
that failed validation. VMx ships no intent type for this. A focus request is
an app-owned object with fixed rules, shown here as a recipe that a test runs.

The rules:

- At most one pending request per owner. A newer request replaces an untaken one.
- A request names a semantic key, never a view element.
- The matching mounted target takes the request once.
- A fallback owner takes a request that no target took, after the targets.
- A detaching view clears the request. Owner disposal drops it and completes the stream.
- Persistent state, such as validation errors, stays queryable state. Never replay it as a request.

<!-- checked-snippet: langs/typescript/tests/unit/focusRequestRecipe.test.ts#focus-request -->

```typescript
// App code, not a VMx type. One pending request; a target takes it once.
class FocusRequests<TKey> {
  #pending: TKey | null = null;
  readonly #requested = new Subject<void>();

  get pending(): TKey | null { return this.#pending; }
  get requested(): Observable<void> { return this.#requested.asObservable(); }

  request(key: TKey): void {
    this.#pending = key; // A newer request replaces an untaken one.
    this.#requested.next();
  }

  consume(key: TKey): boolean { // The matching target takes it once.
    if (this.#pending === null || this.#pending !== key) return false;
    this.#pending = null;
    return true;
  }

  consumeAny(): TKey | null { // The fallback owner takes what is left.
    const key = this.#pending;
    this.#pending = null;
    return key;
  }

  clear(): void { this.#pending = null; } // The view detached.

  dispose(): void {
    this.#pending = null;
    this.#requested.complete();
  }
}
```

<!-- checked-snippet: langs/typescript/tests/unit/focusRequestRecipe.test.ts#focus-request-owner -->

```typescript
class NoteEditorVM extends ComponentVMBase {
  readonly focus = this.own(new FocusRequests<"title" | "body">());

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  rejectApproval(): void {
    this.focus.request("title");
  }
}
```

On the host side, in React: each field subscribes to `requested` in an effect
and calls `element.focus()` when `consume(its key)` returns `true`. When a field
mounts, it also calls `consume(its key)` once, so a request that nobody took
before it mounted is served. The form container subscribes in its own effect,
which React runs after its children's effects, and calls `consumeAny()`. On
unmount, the container calls `clear()`. That ordering is an inference from
React's effect order, so check it in your own host.

Announcements bind an `aria-live` region to persistent state, such as the
error summary. File pickers and downloads run inside the user's event handler,
not through a request: the browser requires transient activation for them. The
ADR, `spec/ADRs/0394-focus-requests-are-an-app-owned-recipe.md`, says why VMx
ships no intent type.

This recipe runs as `langs/typescript/tests/unit/focusRequestRecipe.test.ts`.

## 9.1.13. Large Entity Sets

Do not give each of thousands of entities its own view-model. Each one costs a
lifecycle and its own messages, and [§9.14.4](game-view-layer.md#9144-three-designs-and-their-cost)
gives measurements. Keep one plain row per entity in an application store. Mark
each real change in a [`ChangeSet`](../primitives/builders-collections-tree-utilities.md#6713-change-set),
and let the renderer pack its own buffer from the changes. VMx ships no dense
numeric column and no entity table
([ADR-0457](../../../spec/ADRs/0457-no-dense-column-or-entity-table.md)).

The store skips a write that changes nothing:

<!-- checked-snippet: langs/typescript/tests/unit/entityStoreRecipe.test.ts#entity-store -->

```typescript
/** One row per entity. A write that changes nothing marks nothing. */
class EntityStore<K, Row> {
  readonly changes = new ChangeSet<K>();
  readonly #rows = new Map<K, Row>();
  readonly #equals: (a: Row, b: Row) => boolean;

  constructor(equals: (a: Row, b: Row) => boolean) {
    this.#equals = equals;
  }

  get(key: K): Row | undefined {
    return this.#rows.get(key);
  }

  keys(): Iterable<K> {
    return this.#rows.keys();
  }

  /** Pass a new row for each change. A row that was changed in place equals itself. */
  set(key: K, row: Row): void {
    const previous = this.#rows.get(key);
    if (previous !== undefined && this.#equals(previous, row)) return;
    this.#rows.set(key, row);
    if (previous === undefined) this.changes.markAdded(key);
    else this.changes.markChanged(key);
  }

  delete(key: K): void {
    if (this.#rows.delete(key)) this.changes.markRemoved(key);
  }

  dispose(): void {
    this.changes.dispose();
  }
}
```

The buffer keeps one slot per entity. A slot belongs to the renderer, and it
changes when a removal moves the last entity:

<!-- checked-snippet: langs/typescript/tests/unit/entityStoreRecipe.test.ts#instance-buffer -->

```typescript
/**
 * A renderer-owned buffer with `stride` floats per entity, packed without holes:
 * a removal moves the last entity into the freed slot. `apply` writes only the
 * slots that a taken diff touches, and then reports each of them once.
 */
class InstanceBuffer<K, Row> {
  readonly data: Float32Array;
  readonly #stride: number;
  readonly #write: (row: Row, out: Float32Array, offset: number) => void;
  readonly #slotOf = new Map<K, number>();
  readonly #keyAt: K[] = [];

  constructor(options: {
    readonly capacity: number;
    readonly stride: number;
    readonly write: (row: Row, out: Float32Array, offset: number) => void;
  }) {
    this.#stride = options.stride;
    this.#write = options.write;
    this.data = new Float32Array(options.capacity * options.stride);
  }

  /** The number of entities to draw. */
  get count(): number {
    return this.#keyAt.length;
  }

  apply(
    diff: ChangeSetDiff<K>,
    rowOf: (key: K) => Row | undefined,
    upload: (start: number, count: number) => void,
  ): void {
    const stride = this.#stride;
    const touched = new Set<number>();
    for (const key of diff.removed) {
      const slot = this.#slotOf.get(key);
      if (slot === undefined) continue;
      const last = this.#keyAt.length - 1;
      const moved = this.#keyAt.pop() as K;
      this.#slotOf.delete(key);
      if (slot === last) continue;
      this.data.copyWithin(slot * stride, last * stride, (last + 1) * stride);
      this.#keyAt[slot] = moved;
      this.#slotOf.set(moved, slot);
      touched.add(slot);
    }
    for (const key of [...diff.added, ...diff.changed]) {
      const row = rowOf(key);
      if (row === undefined) continue; // Deleted after the take: the next diff removes it.
      const slot = this.#slotOf.get(key) ?? this.#append(key);
      this.#write(row, this.data, slot * stride);
      touched.add(slot);
    }
    for (const slot of touched) {
      if (slot < this.count) upload(slot * stride, stride);
    }
  }

  #append(key: K): number {
    const slot = this.#keyAt.length;
    // A typed array ignores a write past its end, so a full buffer must fail here.
    if ((slot + 1) * this.#stride > this.data.length) throw new RangeError("The buffer is full.");
    this.#keyAt.push(key);
    this.#slotOf.set(key, slot);
    return slot;
  }
}
```

The host takes the changes once per rendered frame, so several simulation ticks
become one upload:

<!-- checked-snippet: langs/typescript/tests/unit/entityStoreRecipe.test.ts#entity-tick -->

```typescript
const store = new EntityStore<number, Unit>((a, b) => a.x === b.x && a.y === b.y);
const buffer = new InstanceBuffer<number, Unit>({
  capacity: 10_000,
  stride: 2,
  write: (unit, out, offset) => {
    out[offset] = unit.x;
    out[offset + 1] = unit.y;
  },
});
// Once per rendered frame: take everything that changed since the last frame.
const frame = (): void => {
  buffer.apply(store.changes.take(), (id) => store.get(id), uploadRange);
};
```

- **One take per frame.** `take` empties the set, so a second take in the same
  frame gets nothing. With several buffers, take once and pass the same diff to
  each one.
- **A new buffer starts from all keys.** Apply a diff with `[...store.keys()]` as
  `added` to a buffer that starts late, or to a larger one that replaces a full
  buffer.
- **Draw `buffer.count` entities.** In three.js, `upload` calls
  `attribute.addUpdateRange(start, count)`. After `apply`, set
  `attribute.needsUpdate = true` and `mesh.count = buffer.count`.
- **Dispose the store with its owner.** Disposal ends the `pending` stream of the
  change set.

The frame loop sets the pace here. A view without a frame loop can sample, as
[High-Rate Series](../primitives/state-reactive-helpers.md#65311-high-rate-series)
shows. Keep view-models for what the user acts on, such as a selection panel:
[A Game View Layer On VMx](game-view-layer.md) shows these facades and the
commands.

This recipe runs as `langs/typescript/tests/unit/entityStoreRecipe.test.ts`.
