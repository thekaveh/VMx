# 7.4. TypeScript

## 7.4.1. Snapshot

- Current source: TypeScript 3.31.0 implementing spec 3.30.0
- Install and package status: see [Installation](../installation.md) and
  [Availability](../index.md#11-availability).
- Reactive primitive: `rxjs`
- Runtime floor: Node 20.5.0; CI runs the built package on that exact version and
  the tests on Node 22, 24, and 26
- Browser and bundler floor: the published JavaScript uses ES2022 class syntax
  (static blocks, private methods). A bundler must parse it. A browser that loads
  it without a transpile step needs Chrome 94, Firefox 93 or Safari 16.4, or later
- Package name: `@thekaveh/vmx`
- Bundles: dual ESM + CJS, with `notifications`, `conformance`, `testing`, and
  `devtools` subpaths, and the spec fixtures as JSON under `fixtures/*`
- Bundle size (gzip, `rxjs` excluded; upper bounds that `npm run check:size`
  enforces): root 43,500; notifications 2,300; conformance 5,100; testing 8,300;
  devtools 3,500 bytes
- Naming idiom: camelCase

## 7.4.2. What To Reach For

TypeScript is the best fit when you want browser-safe VMx usage with modern
bundlers, React-style external-store wiring, or a shared VM layer across web
and desktop webview hosts.

## 7.4.3. Serviced Collections

`ServicedObservableCollection<T>` exposes a local `collectionChanged`
observable and can forward the same message to an optional hub:

```typescript
const notes = new ServicedObservableCollection<Note>(hub);
const local = notes.collectionChanged.subscribe(message => render(message));

notes.push(first);
notes.push(second);
notes.replace(0, revised);           // setAt remains an alias
notes.move(0, notes.length - 1);     // one Move locally, then on the hub
notes.replaceAll(serverSnapshot);    // one Reset

local.unsubscribe();
```

`remove` deletes only the first `indexOf` match. `removeAt`, `replace`, and
`move` require integer positions in range. Collection messages carry legacy
`index` plus `oldIndex` / `newIndex`. The
[Serviced Mutation Contract](../primitives/builders-collections-tree-utilities.md#677-serviced-mutation-contract)
gives the shared rules for bounds, no-op cases, delivery order, and item
ownership.

Choose `ObservableList<T>` for list-local batching and the `Count` channel.

Use `KeyedServicedObservableCollection<TKey,TItem>` when that ordered list also
needs captured-key access:

```typescript
const notesById = new KeyedServicedObservableCollection<string, Note>({
  keyOf: note => note.id,
  hub,
});
notesById.push(first);
const note = notesById.get(first.id);
const added = notesById.upsert(revised); // false: Replace at stable position
const removed = notesById.delete(first.id);
```

`has` tests membership. `pop` and native `splice` behavior remain available;
splice projects inserted items and validates the complete candidate atomically
before commit.

Mutating `id` does not rekey the membership. The
[Keyed Serviced Mutation Contract](../primitives/builders-collections-tree-utilities.md#678-keyed-serviced-mutation-contract)
gives the shared rules for captured keys, atomic failures, costs, and hub
delivery.

## 7.4.4. Imperative Engine Bridge

`subscribeValue` returns an RxJS `Subscription` and uses `Object.is` unless an
`equality` option is supplied:

```typescript
const exposureSubscription = subscribeValue(
  cameraVm,
  vm => vm.model.exposure,
  exposure => { material.uniforms.exposure.value = exposure; },
  { fireImmediately: true },
);

// Host adapter disposal:
exposureSubscription.unsubscribe();
```

The
[Imperative Selected-State Bridge](../primitives/services-messages-dispatching.md#666-imperative-selected-state-bridge)
gives the shared callback, reevaluation, and ownership rules.

## 7.4.5. Raw Message Predicates

The package root and message barrel export four filter-safe type predicates:

| Call                                                                                | Narrowed message                                                   |
| ----------------------------------------------------------------------------------- | ------------------------------------------------------------------ |
| `isPropertyChanged(message)` or `isPropertyChanged(message, { propertyName? })`     | `PropertyChangedMessage<unknown>`                                  |
| `isPropertyChanged(message, { sender, propertyName? })`                             | `PropertyChangedMessage<TSender>` inferred from the checked sender |
| `isPropertyChanged(message, { sender, propertyName })` with a key of the sender     | `PropertyChangedMessage<TSender>`; editors offer the sender's keys |
| `isCollectionChanged(message)` or any source/action constraints                     | `CollectionChangedMessage<unknown>`                                |
| `isConstructionStatusChanged(message)` or its sender/status constraints             | `ConstructionStatusChangedMessage`                                 |
| `isTreeStructureChanged(message)` or `isTreeStructureChanged(message, { change? })` | `TreeStructureChangedMessage<unknown, unknown>`                    |
| `isTreeStructureChanged(message, { sender, change? })`                              | `TreeStructureChangedMessage<TSender, unknown>`                    |

Each predicate also has a unary overload, so calls such as
`messages.filter(isPropertyChanged)` and RxJS
`filter(isPropertyChanged)` narrow without a consumer cast. Sender
narrowing requires a supplied sender. Collection predicates always retain an
`unknown` payload, even for a typed `ServicedObservableCollection<TItem>` source,
because source identity cannot prove the independently constructed message item
type. Optional constraint fields use own-property presence, so a field explicitly
supplied as `undefined` compares exactly instead of behaving like an omitted
field.

Use these predicates for mixed raw message arrays and streams. When the hub,
sender, and property are already known, `whenPropertyChanged` is the shorter
message-returning helper; it also takes an array of property names for one
sender (ADR-0160), while `propertyValueChangedMessagesFor` emits the
property's current value. With a typed sender, `whenPropertyChanged` and
`isPropertyChanged` offer the sender's property names in the editor, and any
other string still compiles (ADR-0344). `propertyValueChangedMessagesFor`
accepts only the sender's own property names.

Each predicate also matches a message from a second copy of the package: it
classifies by class, then by shape (ADR-0163 for trees; for the other three, the
message's own fields must be exactly those of the class, ADR-0342).
`subscribeValue`, `whenPropertyChanged`, `propertyValueChangedMessagesFor` and the
testing recorders use the predicates, so they accept such a message too.

These predicates are TypeScript-only; see ADR-0094, ADR-0163, ADR-0342 and ADR-0344.

## 7.4.6. Consumer Conformance Adapter

The optional `@thekaveh/vmx/conformance` subpath validates versioned JSON
operation/assertion suites and executes consumer factories without depending on
a test framework. It is isolated from the root runtime entry. Full schema,
factory, teardown, diagnostics, and non-goal guidance lives in
[Specification & Conformance](../specification-conformance.md).

The validator is compiled at build time, so the package has no runtime dependency.

## 7.4.7. Runner-Neutral Testing Support

The `@thekaveh/vmx/testing` subpath is isolated from the root runtime entry.
The root `@thekaveh/vmx` entry re-exports nothing from it, and the package
remains `sideEffects: false`. The subpath adds:

- `RecordingMessageHub`, which retains real delivery order;
- `createTestServices()` and `ManualDispatcher`, which separates explicitly
  flushed foreground and background queues and counts the work waiting in each
  (`queuedCount`, `foregroundQueuedCount`, `backgroundQueuedCount`);
- semantic property, serviced-collection, and `ObservableList` recorders that
  own their subscriptions;
- parameterless, parameterized, and async command doubles that control
  admission, faults, completion, and cancellation; and
- `createFormHarness()`, which drives the real FormVM state machine through
  set, approve, deny, validation, and persistence failures.

The helpers return ordinary readonly records and import no Vitest or Jest API,
so they work with any runner. Every disposable helper has idempotent
`dispose()`. `RecordingMessageHub`, the recorders, the command doubles, and the
form harness also expose `clear()`, which drops recorded history.

To check a test's messages, compare the whole recorded list, for example
`expect(changes.propertyNames).toEqual(["total"])`, so an extra message fails
the test. A test that uses `ManualDispatcher` ends with
`expect(dispatcher.queuedCount).toBe(0)`, so work still queued at the end
cannot hide.

The subpath follows TypeScript-package SemVer. Incompatible removal waits for a
major release. Replacements are deprecated in declarations, documentation, and
the changelog first.

```typescript
import { createTestServices, recordPropertyChanges } from "@thekaveh/vmx/testing";

const services = createTestServices();
const changes = recordPropertyChanges(services.hub, { sender: viewModel });
viewModel.refresh();
expect(changes.propertyNames).toContain("model");
changes.dispose();
services.dispose();
```

The `sender` filter is optional. Without it, one recorder keeps the property
messages of every sender on a shared hub, in delivery order:

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#record-every-sender -->

```typescript
const services = createTestServices();
const first = new ComponentVMOf({
  name: "first",
  model: 1,
  hub: services.hub,
  dispatcher: services.dispatcher,
});
const second = new ComponentVMOf({
  name: "second",
  model: 1,
  hub: services.hub,
  dispatcher: services.dispatcher,
});
// No sender filter: the recorder keeps every sender on the hub.
const changes = recordPropertyChanges(services.hub);

first.model = 2;
second.model = 2;

expect(changes.records.map((record) => record.sender)).toEqual([first, second]);
expect(changes.propertyNames).toEqual(["model", "model"]);
changes.dispose();
services.dispose();
```

### 7.4.7.1. Finding Unowned View-Models

A view-model that was constructed and never disposed, and that no owner holds,
keeps its subscriptions and pending work alive. VMx ships no ownership
diagnostics (ADR-0390), but a test can find such view-models. The hub already
carries every status change, and `walk` lists what a root holds:

<!-- checked-snippet: langs/typescript/tests/unit/unownedViewModelsRecipe.test.ts#unowned-view-models -->

```typescript
/** Tracks the view-models on `hub` that were constructed and are not disposed. */
function trackLiveViewModels(hub: IMessageHub): { readonly live: ReadonlySet<object>; dispose(): void } {
  const live = new Set<object>();
  const subscription = hub.messages.subscribe((message) => {
    if (!isConstructionStatusChanged(message)) return;
    if (message.status === ConstructionStatus.Constructed) live.add(message.sender);
    if (message.status === ConstructionStatus.Disposed) live.delete(message.sender);
  });
  return { live, dispose: () => subscription.unsubscribe() };
}

/** The live view-models that a walk from `root` does not reach. */
function unowned(live: ReadonlySet<object>, root: ComponentVMBase): object[] {
  const owned = new Set<object>(walk(root));
  return [...live].filter((vm) => !owned.has(vm));
}
```

<!-- checked-snippet: langs/typescript/tests/unit/unownedViewModelsRecipe.test.ts#unowned-view-models-use -->

```typescript
const tracker = trackLiveViewModels(hub);
const root = new CompositeVM<ComponentVMOf<string>>({ name: "workspace", hub, dispatcher });
root.add(new ComponentVMOf({ name: "note", model: "a", hub, dispatcher }));
const stray = new ComponentVMOf({ name: "stray", model: "b", hub, dispatcher });
root.construct();
stray.construct(); // nobody owns it, and nobody will dispose it

expect(unowned(tracker.live, root)).toEqual([stray]);
tracker.dispose();
```

- **One hub.** The tracker sees view-models on the hub it watches. Watch each
  hub of the application.
- **Ownership is yours.** `walk` visits container children only. A member
  view-model registered with `ownMember()` is not a child: also walk from each
  member, and add what that walk returns to the owned set.
- **Start early.** Create the tracker before the view-models are constructed.

This recipe runs as `langs/typescript/tests/unit/unownedViewModelsRecipe.test.ts`.

## 7.4.8. DevTools Observability

The `@thekaveh/vmx/devtools` subpath keeps optional observability out of the
root bundle. `observeHub()` emits transport-neutral events for a custom sink.
`connectReduxDevtools()` adapts them to a structurally typed Redux DevTools
extension without adding an extension dependency. Dispose the bridge before
its owning hub.

Default actions expose only the message type, `senderName`, sequence, and
bounded scalar metadata. VMx never traverses `sender`, models, or collection
items by default. These fields are graph-safe, not necessarily non-sensitive:
consumer-controlled names and scalars can contain identifiers, so redact
actions as well as snapshots when required.

Consumer state exists only when the consumer supplies a named snapshot
selector. An optional per-source serializer can reduce domain values before
bounded JSON sanitization. Circular references, throwing getters, functions,
symbols, and large strings, arrays, and objects are represented safely.
Built-in message names are canonical across ESM and CommonJS builds. Custom
message classes can use `mapAction` for a name that is stable across the
application's own minifier or bundler.

Allow/deny filters run before `sampleEvery`. `throttleMs` coalesces accepted
messages into one action batch, bounds its details with the same serialization
limits, and captures snapshots once at flush. Selector, serializer, redactor,
clock, scheduler, sink, and Redux transport failures are isolated and reported
through `onError` with their phase.

Disposal is idempotent. Pending batches are cancelled when a hub completes, and
reconnecting creates a fresh sequence. `{ extension: null }`, or a missing
Redux DevTools extension, returns a frozen no-op before any hub subscription,
snapshot, or timer exists.

Measured on Node 26.12.1 on an Apple M2 Ultra at commit 43b69fa6, a
`hub.send` without the bridge ran at 2,090,470 messages per second (478.4 ns per
message). Disconnected use, with no extension present, ran at 2,098,541
messages per second (476.5 ns), within run-to-run noise. Connected use, with a
recording extension and no snapshots, ran at 707,273 messages per second
(1,413.9 ns), about 0.94 microseconds more per message, including the
extension's retention and garbage collection. With no extension, the bridge
returns a frozen no-op before any hub subscription, so it adds no measurable
cost. The method timed 200,000 `hub.send` calls per run, with 3 warm-up and 15
measured runs in each of 3 processes, interleaved configurations, and medians
across processes. Browsers, the Node 20 and 22 floors, and a real Redux DevTools
transport were not measured.

The bridge ignores incoming DevTools dispatches. Hub messages do not encode
complete or inverse mutations, so replay, time travel, inverse mutation, and
state reconstruction are out of scope. VMx ships no surface that lets a script or
an agent invoke commands through the bridge or any other channel (ADR-0430). See the
[TypeScript getting-started guide](../getting-started/typescript.md#349-observe-a-hub-safely)
for a complete example.

To replay a session in a test, record the actions of a reducer-style view-model and fold its reducer over them ([Replaying A Recorded Session](../primitives/state-reactive-helpers.md#6556-replaying-a-recorded-session)).

### 7.4.8.1. Tracing Loads And Commands

DevTools events carry a sequence number and a timestamp, not the start and end
of an operation. VMx ships no telemetry hooks (ADR-0391). Trace the work you
hand to VMx instead: wrap a resource loader or a command task, and end one span
per call:

<!-- checked-snippet: langs/typescript/tests/unit/tracedLoaderRecipe.test.ts#traced-loader -->

```typescript
type Outcome = "ok" | "cancelled" | "error";

/** The application's tracer: an OpenTelemetry span, a log line, a metric. */
type StartSpan = (name: string) => { end(outcome: Outcome, error?: unknown): void };

/**
 * Reports one outcome per call. A rejection named "AbortError", or any end
 * after the signal aborted, is a cancellation, as spec 23 §7 classifies it.
 */
function traced<T>(
  name: string,
  startSpan: StartSpan,
  work: (signal: AbortSignal) => Promise<T>,
): (signal: AbortSignal) => Promise<T> {
  return async (signal) => {
    const span = startSpan(name);
    try {
      const value = await work(signal);
      span.end(signal.aborted ? "cancelled" : "ok");
      return value;
    } catch (error) {
      const aborted = signal.aborted || (error as { name?: unknown } | null)?.name === "AbortError";
      span.end(aborted ? "cancelled" : "error", error);
      throw error;
    }
  };
}
```

<!-- checked-snippet: langs/typescript/tests/unit/tracedLoaderRecipe.test.ts#traced-loader-use -->

```typescript
const resource = new AsyncResourceVM({
  name: "metrics",
  hub,
  dispatcher,
  loader: traced("metrics.load", startSpan, (signal) => api.fetch(signal)),
});
const refresh = AsyncRelayCommand.builder()
  .task(traced("metrics.refresh", startSpan, (signal) => resource.refresh(signal)))
  .build();
```

- **One end per call.** Each call ends its span once: `ok`, `cancelled` or
  `error`. A timeout error is an `error`, as spec 23 §7 classifies it.
- **Nesting.** The refresh span starts before its load span and ends after
  it. Pass parent context the way your tracer does, for example the
  active OpenTelemetry context.
- **What a span carries is yours.** The wrapper sees a name, the signal and
  the error. Redact before you export.

This recipe runs as `langs/typescript/tests/unit/tracedLoaderRecipe.test.ts`.

## 7.4.9. Compiler Options For Subclasses

A subclass getter can redefine a member that `ComponentVMBase` owns, such as
`name`, and TypeScript compiles it without a diagnostic. VMx error texts and
the collection-change messages that a composite or group sends read the
getter, so they show the redefined value. Turn on `noImplicitOverride` in
your `tsconfig.json`. It reports each such redefinition as error TS4114:

```json
{
  "compilerOptions": {
    "noImplicitOverride": true
  }
}
```

With the option on, a member that overrides a concrete base member needs the
`override` modifier, for example `protected override _onConstruct()`.
Implementing an abstract member does not need it. The
[reserved-name pitfall](../primitives/viewmodel-families/component-family.md#62312-common-pitfalls)
lists the members that the base class owns.

## 7.4.10. Dialog Services

An `IDialogService` implementer treats an omitted `severity` as `"info"`: it
reads `severity ?? "info"`, because a TypeScript interface cannot carry a
default value.

## 7.4.11. Pointers

- Flavor README:
  [langs/typescript/README.md](../../../langs/typescript/README.md)
- Getting started guide:
  [Getting Started with VMx — TypeScript](../getting-started/typescript.md)
- Example portfolio:
  [Examples overview](../examples/index.md)
- Flagship Notes Workspace:
  [Notes Workspace](../examples/notes-workspace.md)
- React recipe:
  [React Integration](../integration/react.md)

## 7.4.12. Current Example Coverage

- Console: `examples/typescript/console/hello-vmx/`
- React flagship: `examples/typescript/react/notes-showcase/`

The TypeScript README also documents the browser-safety contract and the peer
dependency requirement for `rxjs`.
