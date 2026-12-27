# 6.5. State & Reactive Helpers

## 6.5.1. When To Use It

Use these helpers when the VM shape is already correct, but you need reusable
reactive behavior layered onto it: search, expand/collapse state, derived
values, active-key coordination, edit/revert state, or one asynchronously
acquired presentation value.

## 6.5.2. Shape And Ownership

The main helpers in this area are:

- `SearchableState<TItem>` for debounced filtering/search
- `ExpandableState` for expand/collapse capability composition
- `DerivedProperty<TValue>` for N-source computed values
- `DiscriminatorVM<TKey>` for one active key with modal precedence
- `FormVM<TM>` for snapshot/revert/approve flows
- `AsyncResourceVM<T>` for cancellable Idle/Loading/Ready/Error acquisition

`DiscriminatorVM` and `FormVM` are coordinators with their own pages under
[Specialized ViewModels & Coordinators](viewmodel-families/specialized/index.md).
This page covers how they compose with the other helpers.

Most of these primitives are composed inside a larger VM. `AsyncResourceVM`
is itself a component VM and may be the outer binding boundary for one remote
or otherwise expensive value.

The table and examples below describe the canonical cross-flavor concepts.
Rust's `DerivedProperty` recomputes from one through five owned `ValueStream`
sources (`from_one` … `from_five`). It also accepts N same-typed sources
through `from_sources` and `from_sources_with_write_back`, which panic on an
empty list.

Rust's `ExpandableState` supports explicit initial state, the full capability
triple, and owned disposal.

## 6.5.3. Async Resource State

`AsyncResourceVM<T>` standardizes the state and commands around one async
loader without choosing a transport, cache, route, scheduler policy, or paging
model. Its immutable `state` / `State` snapshot has four statuses:

| Status    | Value                                       | Error   |
| --------- | ------------------------------------------- | ------- |
| `Idle`    | absent                                      | absent  |
| `Loading` | absent, or the retained last accepted value | absent  |
| `Ready`   | current accepted value                      | absent  |
| `Error`   | absent, or the retained last accepted value | present |

The `LoadCommand` is eligible only from Idle. `ReloadCommand` is eligible from
Loading, Ready, or Error, and `CancelCommand` only while Loading. Direct reload
may supersede active work: the latest admitted start wins, so a loader that
ignores cancellation cannot overwrite newer state. Loader faults become Error
state and do not also escape through the async command error channel.

Pass an initial value to start in `Ready` without loading: the `initialValue`
option in TypeScript, the `initialValue` constructor argument in C# and Swift,
the `initial_value=` keyword in Python, and `AsyncResourceVm::with_initial_value`
in Rust. The first new value then comes from `reload`.

In TypeScript, without the compiler option `exactOptionalPropertyTypes`,
`initialValue: undefined` also compiles for a `T` that does not admit
`undefined`, and the resource then starts in `Ready` with `undefined`. To seed
only when a value exists, add the key conditionally:
`...(value !== undefined ? { initialValue: value } : {})`.

The `refresh` and `ensureLoaded` intents (`refresh_async` and
`ensure_loaded_async` in Rust, `RefreshAsync` and `EnsureLoadedAsync` in C#,
`ensure_loaded` in Python) choose the admitted operation from the status, and
neither is a command (ADR-0302, `ARES-014`, `ARES-015`). `refresh` loads from
Idle and reloads from Loading, Ready, or Error; from Loading the reload
supersedes the current operation. `ensureLoaded` loads from Idle, retries from
Error, and starts nothing from Loading or Ready: it completes at once and does
not wait for the current operation. Both are silent no-ops after disposal. Use
`ensureLoaded` for "load when needed" and `refresh` when the caller always
wants a new value.

The `reset` intent (`Reset()` in C#) returns a loaded, failed, or loading
resource to Idle and releases its value. It has no command (ADR-0303,
`ARES-016`, `ARES-017`).

Retention defaults to `DiscardPrevious`, which releases an accepted value
before the replacement load. `RetainPrevious` keeps that value visible while
loading and restores it on cancellation. An optional cleanup callback makes
ownership acquisition-based: discarded, replaced, stale, late-after-dispose,
and terminal accepted values are each cleaned exactly once.

Each successful loader return is a separate ownership unit, even when two
returns are reference-identical. Accepted ownership transfers into stable
resource state; a stale or late successful return retains only its own cleanup
obligation and cannot publish. See the [disposal contract](disposal-contract.md)
for the complete release rules.

In Rust, each load runs its loader on a worker thread while the `load_async`
thread or the command worker waits for it. The waiting thread blocks until the
loader reports or the load is cancelled, superseded, or disposed; it does not
poll. A loader that ignores its token keeps running on its own worker, but the
awaited load completes as soon as cancellation arrives, and the loader's late
value is cleaned once (ADR-0140).

In Python, every operation records the asyncio loop that created its task and
cancellation future. Cancellation and disposal invalidate resource state
synchronously, then perform native signals and late-result registration on that
operation loop. This is an asyncio ownership rule, not a UI-dispatch or general
VM thread-safety promise. See
[Python asyncio dispatcher ownership](services-messages-dispatching.md#669-python-asyncio-dispatcher-ownership)
for the supported synchronous-command sequence and shutdown order.

A loader can also end the current operation by cancelling itself, even when
the VM did not request it (ADR-0199, `ARES-012`). A typical source is a shared
request that another owner cancels. When a current loader ends with its
flavor's native cancellation signal, the VM restores the saved stable state, as
`Cancel` does. Awaiters and commands complete normally, and nothing enters
Error or a command error channel.

| Flavor     | Native cancellation signal                   |
| ---------- | -------------------------------------------- |
| C#         | `OperationCanceledException`, from any token |
| Python     | `asyncio.CancelledError`                     |
| TypeScript | a rejection whose `name` is `"AbortError"`   |
| Swift      | `CancellationError`                          |
| Rust       | `Err(VmxError::Cancelled)`                   |

A timeout that the flavor reports with a timeout error installs Error, as any
other loader error does. These errors are Python `TimeoutError`, TypeScript
`TimeoutError`, Swift `URLError.timedOut`, and a C#
`OperationCanceledException` whose `InnerException` is a `TimeoutException`. A
timeout that the loader implements by cancelling a token is a cancellation, so
it restores the saved stable state. The cancellation of a superseded loader is
a stale completion, so it never rolls back newer work.

<!-- checked-snippet: langs/python/tests/unit/state/test_async_resource_cancellation_recipe.py#loader-cancellation -->

```python
async def load_profile() -> str:
    # Another owner may cancel the shared request. The CancelledError that
    # reaches this loader settles the VM like Cancel; it never stays Loading.
    return await profiles.shared_request()

profile = AsyncResourceVM(
    name="profile",
    loader=load_profile,
    hub=hub,
    dispatcher=dispatcher,
    retention=AsyncResourceRetention.RETAIN_PREVIOUS,
)
await profile.load()  # Ready("ada")
await profile.reload()  # the shared request is cancelled mid-flight

assert profile.state.status is AsyncResourceStatus.READY
assert profile.state.value == "ada"  # the retained value is restored
assert profile.reload_command.can_execute()  # the next reload is admitted
```

This recipe runs as
`langs/python/tests/unit/state/test_async_resource_cancellation_recipe.py`.

```typescript
const profile = new AsyncResourceVM({
  name: "profile",
  hub,
  dispatcher,
  loader: signal => api.loadProfile(userId, signal),
  retention: AsyncResourceRetention.RetainPrevious,
  cleanupValue: value => value.dispose(),
});

await profile.load();
if (profile.state.status === AsyncResourceStatus.Ready) {
  render(profile.state.value);
}
profile.dispose();
```

To read the value with a fallback, call the value accessor. It returns the value when the state
carries one (`Ready`, or a retained value in `Loading` or `Error`) and the fallback otherwise.
Presence follows the state's shape, so a carried `null`, `None` or `undefined` is returned, not
replaced (ADR-0362, `ARES-020`).

| Flavor     | Value or fallback                            |
| ---------- | -------------------------------------------- |
| C#         | `state.ValueOr(fallback)`                    |
| Python     | `state.value_or(fallback)`                   |
| TypeScript | `asyncResourceValueOr(state, fallback)`      |
| Swift      | `state.value ?? fallback`                    |
| Rust       | `state.value().cloned().unwrap_or(fallback)` |

The accessor is a pure function of one snapshot. Bind the `state` property and call the accessor
where you render. A getter that only wraps it is never announced by its own name, because the
resource announces changes on `state` only (spec 23 §2). VMx has no map, match or combine helper
for states: branch on the status with the language's `switch` or `match` when each state renders
differently.

Use `PagedComposition` or `TokenPagedComposition` when the domain is a page or
cursor sequence; a failed token-page fetch is reported differently (see
[Token-Paged Fetch Failures](builders-collections-tree-utilities.md#6711-token-paged-fetch-failures)).
Keep product-specific client construction and caching outside this primitive
and inject them through the loader closure.

For a pushed connection state that reconnects over time, use the connection
state recipe in [Integration](../integration/index.md) instead.

To add behavior around an `AsyncResourceVM`, such as a retry rule, a poll, or
a load gate, write a view-model that owns the resource as a member instead of
subclassing it. Call `Own(...)` in C#, `_own(...)` in Python, and `own(...)` in
the other flavors, so the resource is disposed with its owner. Only Python and
TypeScript allow a subclass: the class is sealed in C# and `final` in Swift, and
Rust has no class inheritance, so the member form is the only form there. The
polling recipe below shows the pattern in
[Retry, Polling And Cancellation](#6531-retry-polling-and-cancellation).

### 6.5.3.1. Retry, Polling And Cancellation

A resource never starts loading at construct, and only disposal cancels its
load automatically (ADR-0100 §2.7, §4.6). The view-model below loads when it is
constructed, polls while it stays constructed, offers retry after a failure,
and cancels its load at destruct. The poll is a `DelayedTask` whose action
schedules the next tick (spec 11 §6.3):

<!-- checked-snippet: langs/typescript/tests/unit/asyncResourceRecipes.test.ts#polling-panel -->

```typescript
class MetricsPanelVM extends ComponentVMBase {
  readonly resource: AsyncResourceVM<Metric[]>;
  readonly retryCommand: DecoratorCommand;
  readonly #poll: DelayedTask;

  constructor(
    api: MetricsApi,
    hub: IMessageHub,
    dispatcher: IDispatcher,
    scheduler: SchedulerLike,
  ) {
    super({ name: "metrics-panel", hub, dispatcher });
    this.resource = this.own(
      new AsyncResourceVM({
        name: "metrics",
        hub,
        dispatcher,
        loader: (signal) => api.fetch(signal),
        // A reload keeps the last value visible instead of blanking the view.
        retention: AsyncResourceRetention.RetainPrevious,
      }),
    );
    // Retry is a reload, offered only after a failure.
    this.retryCommand = this.own(
      wrapWith(
        this.resource.reloadCommand,
        () => this.resource.state.status === AsyncResourceStatus.Error,
      ),
    );
    // The poll runs on the injected scheduler, never through the dispatcher.
    this.#poll = this.own(new DelayedTask(scheduler));
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  // Poll while constructed: load at once, then reload every 30 s.
  protected override _onConstruct(): void {
    super._onConstruct();
    this.#poll.schedule(0, this.#tick);
  }

  // Each tick schedules the next one.
  readonly #tick = (): void => {
    const { status } = this.resource.state;
    if (status === AsyncResourceStatus.Idle) void this.resource.load();
    // Skip a tick while a load runs; a reload would supersede it.
    else if (status !== AsyncResourceStatus.Loading) void this.resource.reload();
    this.#poll.schedule(30_000, this.#tick);
  };

  protected override _onDestruct(): void {
    this.#poll.cancel();
    this.resource.cancel();
    super._onDestruct();
  }
}
```

- **Retry from Error.** `ReloadCommand` is the retry path (spec 23 §7). The
  wrapper hides retry while the data is current.
- **No rejection handling.** A reload also supersedes a load that
  `LoadCommand` started. A superseded or failed reload completes normally
  (spec 23 §6, §7), so `void this.resource.reload()` needs no rejection
  handler.
- **Tick rule.** A tick loads from Idle, reloads from Ready or Error, and skips
  Loading. Without the skip, an interval shorter than the load supersedes
  every load, and the view never reaches Ready. A polled view needs
  `RetainPrevious`; the default blanks the view at every reload.
- **Cancelling at destruct.** `cancel()` cancels the current operation,
  whichever call started it. To cancel only the loads that one construct
  started, pass the signal of a per-construct `AbortController` to
  `load(signal)` and abort it at destruct.

### 6.5.3.2. Delayed Work By Flavor

Delayed work runs on an injected scheduler through `DelayedTask` (spec 11 §6,
ADR-0219). It never goes through `IDispatcher`. The action runs where the
scheduler runs it, so a host that needs the UI thread passes a UI scheduler.
Schedule the first run in the construct hook, and cancel it in the destruct
hook. Own the task, so that disposal cancels it too.

| Flavor     | Real-time scheduler                           | Test scheduler                                 | Schedule a 30 s run                             |
| ---------- | --------------------------------------------- | ---------------------------------------------- | ----------------------------------------------- |
| C#         | `DefaultScheduler.Instance` or a UI scheduler | `Microsoft.Reactive.Testing.TestScheduler`     | `task.Schedule(TimeSpan.FromSeconds(30), Tick)` |
| Python     | `TimeoutScheduler()` or `AsyncIOScheduler`    | `reactivex.testing.TestScheduler`              | `task.schedule(30.0, tick)`                     |
| TypeScript | `asyncScheduler`                              | rxjs `TestScheduler` or a `SchedulerLike` fake | `task.schedule(30_000, tick)`                   |
| Swift      | `DispatchQueue.main` or `RunLoop.main`        | `VirtualTimeScheduler`                         | `task.schedule(after: 30, tick)`                |
| Rust       | `SystemScheduler`                             | `VirtualTimeScheduler`                         | `task.schedule(Duration::from_secs(30), tick)`  |

- **Polling.** `isPending` is already false when the action starts. The
  action can therefore schedule the next run on the same task.
- **Replacing.** `schedule` replaces a pending action and restarts the delay.
  After `schedule`, `cancel` or `dispose` returns, a replaced action never
  starts.
- **Immediate schedulers.** Do not pass an immediate scheduler. The C#
  `ImmediateScheduler` blocks the caller for the delay, and the Python one
  raises `WouldBlockException` for a delay.
- **Tests.** Inject the virtual-time scheduler and advance it. Due actions run
  on the advancing thread, in due-time order.

### 6.5.3.3. Transient State

A "Copied" label that reverts after two seconds needs one `DelayedTask`. Each
copy schedules the revert again, so the label stays for two seconds after the
last copy:

```typescript
copy(): void {
  this.#copied.value = true;
  this.#revert.schedule(2_000, () => (this.#copied.value = false));
}
```

Dispose the task with the view-model. A test advances the virtual-time
scheduler by two seconds and checks that the label is gone.

### 6.5.3.4. Returning To Idle On A Context Change

When the context changes, for example when a pane is re-pointed to another
item, call `reset()` instead of disposing the resource and building a new one.
The reset cancels in-flight work, releases the value, and leaves the resource
Idle, so the next `refresh()` or `ensureLoaded()` starts from a clean state. A
late result from the cancelled work is stale: its value is cleaned and never
shown. A reset from Idle, or after disposal, publishes nothing.

| Flavor     | Call      |
| ---------- | --------- |
| C#         | `Reset()` |
| Python     | `reset()` |
| TypeScript | `reset()` |
| Swift      | `reset()` |
| Rust       | `reset()` |

### 6.5.3.5. A Query Cache Behind The Loader

`AsyncResourceVM` owns no cache. An application that already uses a query
cache, such as TanStack Query, calls it from the loader; VMx ships no
adapter ([ADR-0370](../../../spec/ADRs/0370-query-cache-behind-the-loader.md)).
The cache decides freshness, retries and request sharing, and the resource
shows the state and keeps latest-start-wins.

- The loader returns `client.fetchQuery(...)`. A fresh cached value needs no
  request, and two resources with one key share one request.
- The value belongs to the cache, so pass no `cleanupValue`.
- The loader does not pass the resource's abort signal to the shared
  request. Cancelling one resource restores its state and leaves the
  request running for the others.
- A cache subscription reloads a started resource when its key is
  invalidated. The view-model owns the subscription, so disposal ends it.

The integration-recipes fixture runs this code against a pinned
`@tanstack/query-core`:

<!-- checked-snippet: examples/typescript/integration-recipes/src/tanstack-query/noteVM.ts -->

```typescript
import { hashKey, type QueryClient } from "@tanstack/query-core";
import {
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVMBase,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "@thekaveh/vmx";

export interface Note {
  readonly id: string;
  readonly title: string;
}

export interface NotesApi {
  fetchNote(id: string, signal: AbortSignal): Promise<Note>;
}

/**
 * The loader reads through a shared TanStack Query cache. The cache decides
 * freshness, retries and request sharing; the resource shows the state.
 */
export class NoteVM extends ComponentVMBase {
  readonly resource: AsyncResourceVM<Note>;

  constructor(
    client: QueryClient,
    api: NotesApi,
    id: string,
    hub: IMessageHub,
    dispatcher: IDispatcher,
  ) {
    super({ name: `note:${id}`, hub, dispatcher });
    const queryKey = ["note", id];
    this.resource = this.own(
      new AsyncResourceVM<Note>({
        name: `note:${id}:resource`,
        hub,
        dispatcher,
        // The value belongs to the cache, so the resource has no cleanupValue.
        loader: () =>
          client.fetchQuery({
            queryKey,
            queryFn: ({ signal }) => api.fetchNote(id, signal),
            staleTime: 30_000,
          }),
      }),
    );
    // An invalidation of this key reloads a resource that has started.
    const hash = hashKey(queryKey);
    this.own(
      client.getQueryCache().subscribe((event) => {
        if (
          event.type === "updated" &&
          event.action.type === "invalidate" &&
          event.query.queryHash === hash &&
          this.resource.state.status !== AsyncResourceStatus.Idle
        ) {
          void this.resource.reload();
        }
      }),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }
}
```

### 6.5.3.6. Sharing One In-Flight Request

An `AsyncResourceVM` owns one loader and at most one operation (spec 23 §1).
VMx ships no request-sharing helper
([ADR-0371](../../../spec/ADRs/0371-no-shared-request-helper.md)). When two
view-models load the same key at once, share the request inside their loaders.
Each caller passes its own signal; the shared fetch stops only when every
caller has left:

<!-- checked-snippet: langs/typescript/tests/unit/sharedRequestRecipe.test.ts#shared-request -->

```typescript
/**
 * Runs one fetch per key at a time. Each caller passes its own signal, and the
 * fetch is aborted only when every caller has left. A settled fetch is
 * forgotten at once, so this is not a cache.
 */
class SharedRequests<K, V> {
  readonly #fetch: (key: K, signal: AbortSignal) => Promise<V>;
  readonly #flights = new Map<
    K,
    { readonly result: Promise<V>; readonly controller: AbortController; callers: number }
  >();

  constructor(fetch: (key: K, signal: AbortSignal) => Promise<V>) {
    this.#fetch = fetch;
  }

  request(key: K, signal: AbortSignal): Promise<V> {
    if (signal.aborted) return Promise.reject(callerLeft());
    let flight = this.#flights.get(key);
    if (flight === undefined) {
      const controller = new AbortController();
      const started = { result: this.#fetch(key, controller.signal), controller, callers: 0 };
      const forget = (): void => {
        if (this.#flights.get(key) === started) this.#flights.delete(key);
      };
      started.result.then(forget, forget);
      this.#flights.set(key, started);
      flight = started;
    }
    const joined = flight;
    joined.callers += 1;
    let leave = (): void => {};
    const left = new Promise<never>((_resolve, reject) => {
      leave = () => {
        joined.callers -= 1;
        if (joined.callers === 0) {
          // The last caller left: forget the flight and abort its fetch.
          if (this.#flights.get(key) === joined) this.#flights.delete(key);
          joined.controller.abort();
        }
        reject(callerLeft());
      };
    });
    signal.addEventListener("abort", leave, { once: true });
    return Promise.race([joined.result, left]).finally(() => {
      signal.removeEventListener("abort", leave);
    });
  }
}

/** The loader's own cancellation signal (spec 23 §7). */
const callerLeft = (): Error => new DOMException("The caller left the request.", "AbortError");
```

A caller that leaves ends its loader with an `AbortError`, so that resource
restores its stable state (spec 23 §7). The other callers keep loading:

<!-- checked-snippet: langs/typescript/tests/unit/sharedRequestRecipe.test.ts#shared-request-use -->

```typescript
const profiles = new SharedRequests(fetch);
// Two resources, one request. Share only values that need no cleanup:
// both resources receive the same object.
const header = new AsyncResourceVM({
  name: "header",
  hub,
  dispatcher,
  loader: (signal) => profiles.request(userId, signal),
});
const sidebar = new AsyncResourceVM({
  name: "sidebar",
  hub,
  dispatcher,
  loader: (signal) => profiles.request(userId, signal),
});
```

- **Values that need cleanup.** Every caller receives the same value, so do
  not share a value that `cleanupValue` releases (spec 23 §9). Share the data
  and build one owned resource per loader.
- **Not a cache.** A settled request is forgotten at once.
- **Abandoned work.** An entry lives only while a caller waits. A fetch that
  ignores the signal still runs, but nobody receives its result.
- **Scope.** Create one `SharedRequests` per account or document, never a
  process-wide global.

This recipe runs as `langs/typescript/tests/unit/sharedRequestRecipe.test.ts`.

### 6.5.3.7. Retry With Backoff And Timeouts

`Reload` from `Error` is retry (spec 23 §7). VMx ships no automatic retry or
timeout wrapper
([ADR-0372](../../../spec/ADRs/0372-no-retry-or-timeout-wrapper.md)). A loader
that is safe to repeat, such as a read, can retry inside itself. Wait with
`DelayedTask` on the injected scheduler, so tests use virtual time
(§6.5.3.2):

<!-- checked-snippet: langs/typescript/tests/unit/retryLoaderRecipe.test.ts#retry-loader -->

```typescript
/** Waits on the injected scheduler. An abort ends the wait at once. */
function delay(ms: number, scheduler: SchedulerLike, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const task = new DelayedTask(scheduler);
    const stop = (): void => {
      task.dispose();
      reject(new DOMException("The wait was aborted.", "AbortError"));
    };
    if (signal.aborted) {
      stop();
      return;
    }
    signal.addEventListener("abort", stop, { once: true });
    task.schedule(ms, () => {
      signal.removeEventListener("abort", stop);
      task.dispose();
      resolve();
    });
  });
}

interface RetryPolicy {
  /** Attempts in total, the first one included. */
  readonly attempts: number;
  /** The wait, in milliseconds, after failed attempt `attempt`. */
  readonly delayMs: (attempt: number) => number;
  /** Retry only errors that the operation declares transient. */
  readonly retryIf: (error: unknown) => boolean;
  readonly scheduler: SchedulerLike;
}

/** Wraps a loader that is safe to repeat. Cancellation is never retried. */
function withRetry<T>(
  load: (signal: AbortSignal) => Promise<T>,
  policy: RetryPolicy,
): (signal: AbortSignal) => Promise<T> {
  return async (signal) => {
    for (let attempt = 1; ; attempt += 1) {
      try {
        return await load(signal);
      } catch (error) {
        if (signal.aborted || attempt >= policy.attempts || !policy.retryIf(error)) throw error;
      }
      await delay(policy.delayMs(attempt), policy.scheduler, signal);
    }
  };
}

/**
 * Fails with a "TimeoutError", which spec 23 §7 installs as Error. A value
 * that arrives after the timeout goes to `cleanup`, if the value is owned.
 */
function withTimeout<T>(
  load: (signal: AbortSignal) => Promise<T>,
  ms: number,
  scheduler: SchedulerLike,
  cleanup?: (lateValue: T) => void,
): (signal: AbortSignal) => Promise<T> {
  return (signal) => {
    const inner = new AbortController();
    const forward = (): void => inner.abort(signal.reason);
    const timer = new DelayedTask(scheduler);
    if (signal.aborted) forward();
    else signal.addEventListener("abort", forward, { once: true });
    let timedOut = false;
    return new Promise<T>((resolve, reject) => {
      timer.schedule(ms, () => {
        timedOut = true;
        const timeout = new DOMException(`No result after ${ms} ms.`, "TimeoutError");
        inner.abort(timeout);
        reject(timeout);
      });
      load(inner.signal).then((value) => {
        if (timedOut) cleanup?.(value);
        else resolve(value);
      }, reject);
    }).finally(() => {
      timer.dispose();
      signal.removeEventListener("abort", forward);
    });
  };
}
```

The resource sees one load and stays Loading until the last attempt ends.
Inject the random source of the jitter, so a test can fix it:

<!-- checked-snippet: langs/typescript/tests/unit/retryLoaderRecipe.test.ts#retry-loader-use -->

```typescript
const metrics = new AsyncResourceVM({
  name: "metrics",
  hub: new MessageHub(),
  dispatcher: NullDispatcher.INSTANCE,
  loader: withRetry((signal) => fetch(signal), {
    attempts: 3,
    // 1 s, then 2 s, each with up to 50 % jitter from an injected source.
    delayMs: (attempt) => 1_000 * 2 ** (attempt - 1) * (1 + random() / 2),
    retryIf: (error) => error instanceof Transient,
    scheduler,
  }),
});
```

- **Off by default.** A loader without `withRetry` makes one attempt.
- **Cancellation is never retried.** `cancel()`, a newer load and disposal
  abort the signal; a pending wait ends at once and no attempt follows.
- **Total deadline.** `withTimeout(withRetry(load, policy), ms, scheduler)`
  bounds all attempts. For a limit per attempt, wrap the other way and let
  `retryIf` accept the `TimeoutError`.
- **A timeout is an error.** `TimeoutError` installs Error (spec 23 §7). A
  value that arrives after the timeout never reaches the resource; pass the
  last argument of `withTimeout` to release owned values.
- **Later retries.** Nothing retries while nobody loads. To try again later,
  schedule a `reload()` as the polling recipe in §6.5.3.1 does.

This recipe runs as `langs/typescript/tests/unit/retryLoaderRecipe.test.ts`.

### 6.5.3.8. Streamed Results

`AsyncResourceVM` presents one value (spec 23). VMx ships no streaming
resource ([ADR-0373](../../../spec/ADRs/0373-no-streaming-resource-type.md)).
A source that yields many items, such as a log tail or generated text, binds
to a `ComponentVMOf` whose model is an immutable snapshot:

<!-- checked-snippet: langs/typescript/tests/unit/streamedResultsRecipe.test.ts#streamed-results -->

```typescript
type StreamStatus = "idle" | "streaming" | "stopped" | "done" | "failed";

interface StreamState<T> {
  readonly status: StreamStatus;
  readonly items: readonly T[];
  readonly error?: unknown;
}

interface StreamOptions<T> {
  readonly source: (signal: AbortSignal) => AsyncIterable<T>;
  /** The newest items kept; older ones are released. */
  readonly maxItems: number;
  /** Releases an owned item that leaves the view-model. */
  readonly release?: (item: T) => void;
  readonly hub: IMessageHub;
  readonly dispatcher: IDispatcher;
}

/** Shows one stream at a time. Stop keeps what arrived; reset clears it. */
class StreamedResultsVM<T> extends ComponentVMOf<StreamState<T>> {
  readonly #options: StreamOptions<T>;
  #run: AbortController | null = null;

  constructor(name: string, options: StreamOptions<T>) {
    super({ name, model: { status: "idle", items: [] }, ...options });
    this.#options = options;
  }

  /** Starts a new stream. It ends the previous one and clears its items. */
  async start(): Promise<void> {
    if (this.status === ConstructionStatus.Disposed) return;
    const run = this.#begin();
    this.#replace({ status: "streaming", items: [] });
    try {
      for await (const item of this.#options.source(run.signal)) {
        if (this.#run !== run) {
          this.#options.release?.(item); // late: stop, reset or a newer start won
          return;
        }
        const items = [...this.model.items, item];
        const dropped = items.splice(0, Math.max(0, items.length - this.#options.maxItems));
        this.model = { status: "streaming", items };
        dropped.forEach((old) => this.#options.release?.(old));
      }
      if (this.#run === run) this.model = { status: "done", items: this.model.items };
    } catch (error) {
      if (this.#run === run) this.model = { status: "failed", items: this.model.items, error };
    } finally {
      if (this.#run === run) this.#run = null;
    }
  }

  /** Ends the stream and keeps the items that arrived. */
  stop(): void {
    if (this.#run === null) return;
    this.#begin(); // ends the current run
    this.#run = null;
    this.model = { status: "stopped", items: this.model.items };
  }

  /** Ends the stream and clears its items, as a change of context does. */
  reset(): void {
    if (this.status === ConstructionStatus.Disposed) return;
    this.#begin();
    this.#run = null;
    this.#replace({ status: "idle", items: [] });
  }

  protected override _onDispose(): void {
    this.#run?.abort();
    this.#run = null;
    // The model cannot change once disposed, so release the items directly.
    this.model.items.forEach((item) => this.#options.release?.(item));
    super._onDispose();
  }

  #begin(): AbortController {
    this.#run?.abort();
    this.#run = new AbortController();
    return this.#run;
  }

  #replace(next: StreamState<T>): void {
    const old = this.model.items;
    this.model = next;
    old.forEach((item) => this.#options.release?.(item));
  }
}
```

- **Stop keeps, reset clears.** `stop()` ends the stream and keeps what
  arrived. `reset()` and a new `start()` clear it, as a change of context
  does. A cancelled `AsyncResourceVM` load returns to Idle instead (spec 23
  §7), which is why a stream does not use it. This `reset()` is the
  view-model's own method. `AsyncResourceVM.reset()` (spec 23 §4) is a
  separate intent that returns a resource to Idle.
- **Bounded.** The view-model keeps the newest `maxItems` items and releases
  the rest.
- **One stream at a time.** Each start, stop or reset aborts the previous
  run's signal. An item that a superseded source still yields is released and
  never shown.
- **Partial failure.** A failure keeps the items that arrived, with the error.
- **Owned items.** `release` runs once for each item that leaves the
  view-model, including at disposal. After disposal, `start()`, `stop()` and
  `reset()` do nothing.

This recipe runs as `langs/typescript/tests/unit/streamedResultsRecipe.test.ts`.

### 6.5.3.9. Progress And Job Items

VMx ships no job view-model
([ADR-0424](../../../spec/ADRs/0424-no-job-item-package.md)). Build one item
from a component view-model that holds the progress state and a gated cancel
`RelayCommand`, and hold the items in a `CompositeVM`. Follow these rules:

1. **A terminal state is final.** After succeeded, failed or cancelled, ignore
   any report that is not terminal, and disable the cancel command.
1. **Unknown totals stay unknown.** When the total is absent, the fraction and
   the remaining time are absent too. A queue total is absent when any item
   total is absent.
1. **Rate comes from the scheduler.** Take the scheduler at construction
   (chapter 11 §6.1) and keep samples of `(now, done)` in a fixed window. Report
   no rate below two samples or below a minimum span. Tests advance the
   virtual-time scheduler; they never read a wall clock.
1. **Bound finished items.** Keep at most N finished items. Remove the oldest
   finished items first and dispose each removed item.
1. **Separate the task owner.** The item presents progress. The object that
   runs the task owns it, cancels it on request and drains it before dispose.
1. **Do not reuse `AsyncResourceVM` for progress.** Its cancellation restores the
   saved stable state (chapter 23 §7), so a cancelled job would show no outcome.

### 6.5.3.10. Model Runtime Views

A view of a running language model composes shipped types. VMx has no tensor,
tokenizer or chart type. Create no view-model per token, head or cell. For the
generated text, use [Streamed Results](#6538-streamed-results).

- **Attention slices.** One `AsyncResourceVM` holds the shown slice. The key is
  a field that the loader reads when a load starts. `show` calls `refresh()`,
  which loads from `Idle` and reloads otherwise, so the newest key wins during a
  scrub. `RetainPrevious` keeps the last slice on screen, and `cleanupValue`
  releases each dropped slice once, stale ones included. Call `show` only when
  the key changes, because the same key also starts a new load. Label the view
  from the key of the slice it draws. While a load runs, or after one fails,
  that is still the last slice.
- **Lazy layers.** Each layer row owns one resource and calls `ensureLoaded()`
  when the row expands. The call starts nothing while a load runs or after one
  succeeds, and it retries after an error. A `DiscriminatorVM` picks the stage
  that the view draws, with no load. A new run gets a new view-model, so no layer
  shows data of another run.

<!-- checked-snippet: langs/typescript/tests/unit/llmRuntimeViewRecipes.test.ts#attention-slices -->

```typescript
/** One slice of the attention tensor: a layer and a head. */
interface SliceKey {
  readonly layer: number;
  readonly head: number;
}

/** A loaded slice. `release` frees its buffer. */
interface AttentionSlice {
  readonly key: SliceKey;
  readonly weights: Float32Array;
  release(): void;
}

interface AttentionApi {
  slice(key: SliceKey, signal: AbortSignal): Promise<AttentionSlice>;
}

/** One resource for the shown slice; the newest key wins. */
class AttentionVM extends ComponentVMBase {
  readonly slice: AsyncResourceVM<AttentionSlice>;
  #key: SliceKey;

  constructor(api: AttentionApi, first: SliceKey, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "attention", hub, dispatcher });
    this.#key = first;
    this.slice = this.ownMember(
      new AsyncResourceVM<AttentionSlice>({
        name: "attention.slice",
        hub,
        dispatcher,
        // The loader reads the key when the load starts.
        loader: (signal) => api.slice(this.#key, signal),
        // The last slice stays on screen while the next one loads.
        retention: AsyncResourceRetention.RetainPrevious,
        // Each slice the resource drops, stale ones included, is released once.
        cleanupValue: (slice) => slice.release(),
      }),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  show(key: SliceKey): void {
    this.#key = key;
    // Loads from Idle; otherwise a reload supersedes the running load (ADR-0302).
    void this.slice.refresh();
  }
}
```

The lazy layers:

<!-- checked-snippet: langs/typescript/tests/unit/llmRuntimeViewRecipes.test.ts#lazy-layers -->

```typescript
type Stage = "attention" | "mlp" | "residual";

/** One layer's activations for one run, with one array per stage. */
type LayerActivations = Readonly<Record<Stage, Float32Array>>;

interface ActivationsApi {
  layer(run: string, layer: number, signal: AbortSignal): Promise<LayerActivations>;
}

/** A layer row that loads its activations the first time it expands. */
class LayerVM extends ComponentVMBase {
  readonly expansion = this.own(new ExpandableState());
  readonly activations: AsyncResourceVM<LayerActivations>;

  constructor(api: ActivationsApi, run: string, layer: number, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: `layer-${layer}`, hub, dispatcher });
    this.activations = this.ownMember(
      new AsyncResourceVM<LayerActivations>({
        name: `layer-${layer}.activations`,
        hub,
        dispatcher,
        loader: (signal) => api.layer(run, layer, signal),
      }),
    );
    // ensureLoaded() starts nothing in Loading or Ready, so a later expansion
    // loads nothing; after an Error it retries.
    this.own(
      this.expansion.isExpandedChanged.subscribe((expanded) => {
        if (expanded) void this.activations.ensureLoaded();
      }),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }
}

/** One run: its layers and the stage the view draws. A new run is a new view-model. */
class RunActivationsVM extends ComponentVMBase {
  readonly stage = this.own(new DiscriminatorVM<Stage>("residual"));
  readonly layers: readonly LayerVM[];

  constructor(api: ActivationsApi, run: string, layerCount: number, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: `run-${run}`, hub, dispatcher });
    this.layers = Array.from({ length: layerCount }, (_, layer) =>
      this.ownMember(new LayerVM(api, run, layer, hub, dispatcher)),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }
}
```

These recipes run as `langs/typescript/tests/unit/llmRuntimeViewRecipes.test.ts`.

### 6.5.3.11. High-Rate Series

A live series, such as a training loss, can gain thousands of points a second.
Bound the work in three places:

- **Ingestion.** Append each chunk in one batch scope. The batch sends one
  `Reset` and no `ItemAdded` (spec 21 §3.5), so sample the reset signal.
- **Drawing.** Draw at most once per interval, after a change, with the operator
  of the flavor's reactive library. Rust streams have no time operators, so a
  `DelayedTask` schedules the draw, and only when none is pending
  ([ADR-0440](../../../spec/ADRs/0440-rust-streams-sample-with-delayed-task.md)).
  The draw runs on the scheduler that you pass.
- **Reading.** Draw a fixed number of buckets. Each bucket keeps its minimum,
  maximum and last value, so a spike stays visible. The bucket function is
  application code.

The list keeps every point. To bound its memory, use a
[bounded tail](builders-collections-tree-utilities.md#6791-appending-chunks-and-bounded-tails),
which also sends one `Reset` per chunk.

| Flavor     | Batch scope                    | Reset signal                                         | Draw at most once per interval                        |
| ---------- | ------------------------------ | ---------------------------------------------------- | ----------------------------------------------------- |
| C#         | `using (points.BatchUpdate())` | `Reset` event, through `Observable.FromEventPattern` | `Sample(interval, scheduler)`                         |
| Python     | `with points.batch_update():`  | `on_reset`                                           | `ops.sample(interval, scheduler=scheduler)`           |
| TypeScript | `points.withBatch(...)`        | `reset`                                              | `auditTime(interval, scheduler)`                      |
| Swift      | `points.withBatch { ... }`     | `reset`                                              | `throttle(for:scheduler:latest:)` with `latest: true` |
| Rust       | `points.batch_update(...)`     | `reset()`                                            | `DelayedTask`, scheduled when not pending             |

The TypeScript recipe:

<!-- checked-snippet: langs/typescript/tests/unit/highRateSeriesRecipe.test.ts#high-rate-series -->

```typescript
interface Point {
  readonly step: number;
  readonly value: number;
}

interface Bucket {
  readonly step: number;
  readonly min: number;
  readonly max: number;
  readonly last: number;
}

/** Appends one arriving chunk in one batch: one reset, at most one Count. */
function ingest(points: ObservableList<Point>, chunk: readonly Point[]): void {
  points.withBatch(() => {
    for (const point of chunk) points.push(point);
  });
}

/** At most `count` buckets, each with the minimum, maximum and last value. */
function bucketSeries(points: readonly Point[], count: number): Bucket[] {
  const size = Math.max(1, Math.ceil(points.length / count));
  const buckets: Bucket[] = [];
  points.forEach(({ step, value }, index) => {
    const open = buckets.at(-1);
    if (open === undefined || index % size === 0) {
      buckets.push({ step, min: value, max: value, last: value });
    } else {
      buckets[buckets.length - 1] = {
        step: open.step,
        min: Math.min(open.min, value),
        max: Math.max(open.max, value),
        last: value,
      };
    }
  });
  return buckets;
}

/** Draws at most once per interval, from the latest list, after a change. */
function drawSampled(
  points: ObservableList<Point>,
  intervalMs: number,
  buckets: number,
  scheduler: SchedulerLike,
  draw: (view: Bucket[]) => void,
): Subscription {
  return points.reset
    .pipe(auditTime(intervalMs, scheduler))
    .subscribe(() => draw(bucketSeries(points.toArray(), buckets)));
}
```

The Rust recipe:

<!-- checked-snippet: langs/rust/tests/high_rate_series_recipe.rs#rust-high-rate-series -->

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    step: u64,
    value: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bucket {
    step: u64,
    min: f64,
    max: f64,
    last: f64,
}

/// Appends one arriving chunk in one batch: one reset, at most one `Count`.
fn ingest(points: &ObservableList<Point>, chunk: &[Point]) {
    points.batch_update(|| chunk.iter().for_each(|point| points.push(*point)));
}

/// At most `count` buckets, each with the minimum, maximum and last value.
fn bucket_series(points: &[Point], count: usize) -> Vec<Bucket> {
    let size = points.len().div_ceil(count.max(1)).max(1);
    points
        .chunks(size)
        .map(|chunk| Bucket {
            step: chunk[0].step,
            min: chunk.iter().map(|p| p.value).fold(f64::INFINITY, f64::min),
            max: chunk
                .iter()
                .map(|p| p.value)
                .fold(f64::NEG_INFINITY, f64::max),
            last: chunk[chunk.len() - 1].value,
        })
        .collect()
}

/// Draws at most once per interval, from the latest list, after a change.
/// Rust streams have no time operators, so a `DelayedTask` samples the
/// reset signal. Keep both returned values for the life of the view.
fn draw_sampled(
    points: &ObservableList<Point>,
    interval: Duration,
    buckets: usize,
    scheduler: impl Scheduler,
    draw: impl Fn(Vec<Bucket>) + Send + Sync + 'static,
) -> (DelayedTask, EventSubscription) {
    let task = DelayedTask::new(scheduler);
    let (sampler, list, draw) = (task.clone(), points.clone(), Arc::new(draw));
    let subscription = points.reset().subscribe(move |_| {
        // A second `schedule` restarts the delay (DLY-002): schedule only when idle.
        if !sampler.is_pending() {
            let (list, draw) = (list.clone(), Arc::clone(&draw));
            sampler.schedule(interval, move || {
                draw(bucket_series(&list.to_vec(), buckets))
            });
        }
    });
    (task, subscription)
}
```

### 6.5.3.12. Ticks And Interpolation

A game or a simulation runs fixed ticks, such as 20 per second, and draws
frames between them. VMx ships no tick clock and no playback type
([ADR-0460](../../../spec/ADRs/0460-no-playback-clock-type.md)). A small
application class reads the `now()` of the injected scheduler (spec 11 §6.1).
It tells the host which ticks are due, and how far the time is between two
ticks:

<!-- checked-snippet: langs/typescript/tests/unit/tickClockRecipe.test.ts#tick-clock -->

```typescript
/**
 * A fixed-step tick clock on the injected scheduler. The host runs the ticks
 * that `due()` returns, then reads `alpha` to draw. Nothing here publishes.
 */
class TickClock {
  readonly #scheduler: SchedulerLike;
  readonly #ticksPerSecond: number;
  readonly #maxCatchUp: number;
  #startedAt: number;
  #readAt: number;
  #taken = 0;
  #dropped = 0;

  constructor(scheduler: SchedulerLike, ticksPerSecond: number, maxCatchUp: number) {
    if (!(ticksPerSecond > 0 && ticksPerSecond < Infinity)) {
      throw new RangeError("ticksPerSecond must be a positive number");
    }
    if (!Number.isInteger(maxCatchUp) || maxCatchUp < 1) {
      throw new RangeError("maxCatchUp must be a whole number of 1 or more");
    }
    this.#scheduler = scheduler;
    this.#ticksPerSecond = ticksPerSecond;
    this.#maxCatchUp = maxCatchUp;
    this.#startedAt = this.#readAt = scheduler.now();
  }

  /**
   * Takes the ticks to run now: at most `maxCatchUp`, and older ones are
   * dropped. A lockstep game passes the number of ticks that have their orders;
   * the others stay due.
   */
  due(ready = Infinity): number {
    const owed = Math.floor(this.#owed());
    const late = Math.max(owed - this.#maxCatchUp, 0);
    const run = Math.min(owed - late, ready);
    this.#dropped += late;
    this.#taken += late + run;
    return run;
  }

  /** 0 when the last tick was due, 1 one tick length later. Never above 1. */
  get alpha(): number {
    return Math.min(this.#owed(), 1);
  }

  /** Ticks that `due()` skipped because the host fell behind. */
  get dropped(): number {
    return this.#dropped;
  }

  /** The time since the start, in ticks, less the ticks already taken. */
  #owed(): number {
    const now = this.#scheduler.now();
    // A system clock can be set back. Count no time then, or the game stops
    // until the clock reaches its old time again.
    if (now < this.#readAt) this.#startedAt -= this.#readAt - now;
    this.#readAt = now;
    const elapsed = ((now - this.#startedAt) * this.#ticksPerSecond) / 1_000;
    return Math.max(elapsed - this.#taken, 0);
  }
}

/** The values of the previous and the current tick. `T` is never mutated. */
class Sampled<T> {
  #previous: T;
  #current: T;

  constructor(value: T) {
    this.#previous = value;
    this.#current = value;
  }

  /** A jump, such as a spawn: both samples take the value, so nothing slides. */
  snap(value: T): void {
    this.#previous = value;
    this.#current = value;
  }

  /** Call on every tick, also when the value did not change. */
  advance(next: T): void {
    this.#previous = this.#current;
    this.#current = next;
  }

  /** The value to draw at `alpha`, from the previous to the current sample. */
  at(alpha: number, lerp: (from: T, to: T, t: number) => T): T {
    return lerp(this.#previous, this.#current, alpha);
  }
}
```

On each frame, the host runs the due ticks and then draws. Here `world` is the
simulation and `lerp` interpolates between two numbers:

<!-- checked-snippet: langs/typescript/tests/unit/tickClockRecipe.test.ts#tick-clock-frame -->

```typescript
const clock = new TickClock(scheduler, 20, 5); // 20 ticks per second
const position = new Sampled(world.x);

function frame(): void {
  for (let ticks = clock.due(); ticks > 0; ticks -= 1) {
    world.step(); // the simulation never reads the clock
    position.advance(world.x); // the presenter projects each tick
  }
  draw(position.at(clock.alpha, lerp));
}
```

- **One clock.** `DelayedTask` takes the same scheduler (§6.5.3.2), so no second
  timer exists. A test injects a virtual-time scheduler and advances it.
- **Nothing per frame.** A view reads `alpha` and `Sampled.at` when it draws. The
  presenter publishes only when a tick changes a value, as
  [A Game View Layer On VMx](../integration/game-view-layer.md) shows.
- **Even motion.** `alpha` counts from the time when the last tick was due, not
  from the frame that ran it. A drawn value then moves at a steady speed at any
  frame rate, one tick behind the simulation.
- **No extrapolation.** `alpha` stops at 1. In a lockstep game, pass the number
  of ticks that have their orders to `due()`. While a tick waits, it stays due
  and the view holds the current value.
- **Every tick.** Call `advance` for each value on each tick, also when it did
  not change. After a skipped call, the view plays the last step again.
- **Jumps.** Call `snap` for a spawn or a teleport, so the value does not slide
  across the view.
- **The simulation never reads the clock.** `alpha` and `Sampled` belong to the
  view. A simulation that read them would depend on the frame rate.
- **Pauses.** To pause the game, inject a scheduler that the host advances, and
  stop advancing it. A real-time scheduler keeps running, so the first frame
  after a pause runs up to `maxCatchUp` ticks and counts the others in `dropped`.
- **Other flavors.** The same arithmetic applies; the ADR names the type of a
  time difference in each flavor.

## 6.5.4. Reactive Search Sources

`SearchableState<TItem>` always keeps its existing lazy item supplier. Add the
optional source-change signal when the supplier can mutate while the search
term stays unchanged. Every signal immediately re-reads the supplier with the
current term; it does not wait for, cancel, or restart term debounce.

Construction starts no term debounce. Without a signal, a supplier change
after construction reaches the filtered output only through `search()` or a
term change (`SRCH-008`, ADR-0198).

| Flavor     | Optional source input                          |
| ---------- | ---------------------------------------------- |
| C#         | `IObservable<Unit> sourceChanged`              |
| Python     | `Observable[object] source_changes`            |
| TypeScript | `Observable<unknown> sourceChanges`            |
| Swift      | `AnyPublisher<Void, Never> sourceChanges`      |
| Rust       | `new_with_changes` / `from_items_with_changes` |

The signal is transparent to batching: two pulses cause two refreshes, while
one upstream-coalesced pulse after many mutations causes one. A value-equal
result still emits because the pulse may represent meaningful external state.
Signal completion—and signal failure in the error-capable Rx flavors—stops only
automatic refresh; explicit search remains available.

For membership plus current-member changes, compose the aggregate stream rather
than installing item subscriptions inside search:

```typescript
import { map } from "rxjs";
import { AggregateChangeStream, SearchableState } from "@thekaveh/vmx";

const aggregate = AggregateChangeStream.forComponents(components);
const search = new SearchableState({
  items: () => components.snapshot(),
  predicate: (item, term) => item.title.includes(term),
  sourceChanges: aggregate.observe().pipe(map(() => undefined)),
});

// Search owns its pulse subscription; the consumer still owns the aggregate.
search.dispose();
aggregate.dispose();
```

Membership-only consumers can map their collection's structural event directly.
When no signal is supplied, call `search()` to refresh after a mutation.

## 6.5.5. Lifecycle And Messaging

The lifecycle rule is simple: if a helper owns subscriptions, dispose it with
its owner. That matters especially for `DerivedProperty`, `SearchableState`,
`DiscriminatorVM`, and `AsyncResourceVM`.

`DerivedProperty` is also the standard replacement for older ad hoc
initialization-token patterns: subscribe once, multicast value changes, and tear
down cleanly on disposal.

A `DerivedProperty` has two streams (chapter 15 §4.3,
[ADR-0450](../../../spec/ADRs/0450-derived-property-values-stream.md)):

- **`Values`** (`values` in Python, TypeScript and Swift, `values()` in Rust)
  replays the current value to each new subscriber and then delivers each later
  value. Bind a view or another derived property to it.
- **`ValueChanged`** delivers changes only. It does not emit the first value
  (`DPROP-009`), so a binding that uses it can miss a first value that arrives
  later. Use it to count or forward changes.

The `useDerivedProperty` hook of the React adapter follows the first value and
each change by itself. A Rust derived property always has a value.

The [Disposal Contract](disposal-contract.md) inventories which helpers expose
disposal, which last values remain readable, and which streams complete.

A failing transform or source stops only that recompute. The property keeps its last value
and stays subscribed, and the failure is reported on the stream-fed route (chapter 15 §4.2,
ADR-0358). To compare values by another relation, drop equal values before the factory with
the library's distinct-until-changed, as chapter 15 §6 describes.

### 6.5.5.1. Publishing A Derived Value

A `DerivedProperty` is self-contained and sends nothing on the hub (ADR-0011).
To publish a derived value as a view-model property, own the derived property
and forward its `valueChanged` to `_notifyPropertyChanged(name)`:

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#derived-total -->

```typescript
class CartVM extends ComponentVMBase {
  readonly #quantity$ = new BehaviorSubject(1);
  readonly #total: DerivedProperty<number>;

  constructor(prices: Observable<number>, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "cart", hub, dispatcher });
    // Seed every source, so `total` has a value at once (DPROP-001).
    this.#total = this.own(
      fromTwo(prices.pipe(startWith(0)), this.#quantity$, (price, quantity) => price * quantity),
    );
    // A DerivedProperty sends nothing on the hub. Forward each change.
    this.own(this.#total.valueChanged.subscribe(() => this._notifyPropertyChanged("total")));
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get total(): number {
    return this.#total.value;
  }

  get quantity(): number {
    return this.#quantity$.value;
  }

  // No compare-and-assign helper: compare, assign, then notify.
  set quantity(value: number) {
    if (this.#quantity$.value === value) return;
    this.#quantity$.next(value);
    this._notifyPropertyChanged("quantity");
  }
}
```

- **Seed every source.** `fromTwo` waits until each source emits once, and
  `.value` throws until then. A `BehaviorSubject` or `startWith` gives `total`
  a value at construction (DPROP-001).
- **The first value is silent** (DPROP-009, see above). Construction therefore
  publishes no `total` message. A binding reads the getter when it attaches.
- **Ownership.** `own()` disposes the derived property and the forwarding
  subscription with the view-model.

### 6.5.5.2. Comparing Before Notifying

VMx has no compare-and-assign helper, by design (spec 05 §2.3, ADR-0083 §4.4).
`_notifyPropertyChanged` does not compare or assign values. The setter keeps
the idiom: compare, assign, then notify. The `quantity` setter above shows it:
an assignment of the same value returns early and publishes nothing. See
[Authoring A Mutable Property](viewmodel-families/component-family.md#6239-authoring-a-mutable-property)
for the helper name in each flavor.

### 6.5.5.3. Expansion Commands

`ExpandableState` exposes `ExpandCommand`, `CollapseCommand`, and
`ToggleExpansionCommand` (Python `expand_command`, TypeScript and Swift
`expandCommand`, Rust `expand_command()`; ADR-0159). Each command's predicate
is the matching `can*` check, and its `CanExecuteChanged` fires on every
expansion change. The helper builds each command on its first read and owns
it: disposing the helper disposes the commands, which are then inert.
`SetExpanded(value)` sets the state from a Boolean and behaves as `Expand()`
or `Collapse()`.

The helper publishes nothing to a message hub. The owning VM publishes
`isExpanded` with a one-line forwarder, and re-exports the commands it binds:

<!-- checked-snippet: langs/typescript/tests/unit/expandableStateRecipes.test.ts#expansion-forwarder -->

```typescript
class TreeNodeVM extends ComponentVMBase {
  readonly #expansion = this.own(new ExpandableState());
  // The helper owns its commands; the owner only re-exports them.
  readonly toggleCommand = this.#expansion.toggleExpansionCommand;

  constructor(name: string, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name, hub, dispatcher });
    // Declare the capability: hasCapability and walkExpanded read the marker (spec 14 §4).
    declareCapabilities(this, "IExpandable");
    // The one-line forwarder: the owner publishes isExpanded (spec 14 rule 6).
    this.own(
      this.#expansion.isExpandedChanged.subscribe(() => this._notifyPropertyChanged("isExpanded")),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get isExpanded(): boolean {
    return this.#expansion.isExpanded;
  }
}
```

In Rust, the helper reports each new value on its typed `expansion_changes()`
stream. The owner subscribes to that stream and disposes the subscription and
the helper with itself:

<!-- checked-snippet: langs/rust/tests/conformance/expandable.rs#rust-expansion-forwarder -->

```rust
let expansion = ExpandableState::new();
let owner = ComponentVm::new("tree-node");
let forwarder_owner = owner.clone();
let forwarder = expansion
    .expansion_changes()
    .subscribe(move |_expanded| forwarder_owner.notify_property_changed("is_expanded"));
// The owner disposes the subscription and the helper with itself.
let owned_expansion = expansion.clone();
owner.own(move || {
    forwarder.dispose();
    owned_expansion.dispose();
});
```

The helper also keeps its `expanded_changed()` hub, which the expansion
commands use as their trigger.

### 6.5.5.4. Many Typed Sources

The typed factories stop at five sources. `fromSources`, `FromSources` and
`from_sources` erase each source's type, and Rust needs one type for all sources. For more
typed sources, combine them with the library's combine-latest, and pass the combined
stream to a one- or two-source factory (ADR-0357). The derived property's own equality and
disposal apply unchanged. Rust nests two typed factories and disposes both.

TypeScript:

<!-- checked-snippet: langs/typescript/tests/unit/derivedPropertyRecipe.test.ts#derived-six-sources -->

```ts
const name = new BehaviorSubject("ada");
const count = new BehaviorSubject(1);
const tags = new BehaviorSubject<readonly string[]>(["x"]);
const pinned = new BehaviorSubject(false);
const updated = new BehaviorSubject(new Date(0));
const id = new BehaviorSubject(7n);
const summary = fromOne(
  combineLatest({ name, count, tags, pinned, updated, id }),
  ({ name, count, tags, pinned, updated, id }) =>
    `${name.toUpperCase()}:${count + 1}:${tags.join(",")}:${pinned}:${updated.getTime()}:${id}`,
);
```

Python:

<!-- checked-snippet: langs/python/tests/unit/capabilities/test_derived_property_recipe.py#derived-six-sources -->

```python
name = BehaviorSubject("ada")
count = BehaviorSubject(1)
tags: BehaviorSubject[tuple[str, ...]] = BehaviorSubject(("x",))
pinned = BehaviorSubject(False)
updated = BehaviorSubject(dt.datetime(2026, 1, 1))
ident = BehaviorSubject(7)
summary = from_two(
    rx.combine_latest(name, count, tags, pinned),
    rx.combine_latest(updated, ident),
    lambda head, tail: (
        f"{head[0].upper()}:{head[1] + 1}:{','.join(head[2])}:{head[3]}"
        f":{tail[0].year}:{tail[1]}"
    ),
)
```

C#:

<!-- checked-snippet: langs/csharp/tests/VMx.Tests/DerivedPropertyRecipeTests.cs#derived-six-sources -->

```csharp
var name = new BehaviorSubject<string>("ada");
var count = new BehaviorSubject<int>(1);
var tags = new BehaviorSubject<IReadOnlyList<string>>(new List<string> { "x" });
var pinned = new BehaviorSubject<bool>(false);
var updated = new BehaviorSubject<DateTime>(new DateTime(2026, 1, 1));
var id = new BehaviorSubject<long>(7);
using var summary = DerivedProperty.From(
    Observable.CombineLatest(name, count, tags, pinned, updated, id,
        (n, c, t, p, u, i) => (Name: n, Count: c, Tags: t, Pinned: p, Updated: u, Id: i)),
    s => $"{s.Name.ToUpperInvariant()}:{s.Count + 1}:{string.Join(",", s.Tags)}:{s.Pinned}:{s.Updated.Year}:{s.Id}");
```

Swift:

<!-- checked-snippet: langs/swift/Tests/VMxTests/DerivedPropertyRecipeTests.swift#derived-six-sources -->

```swift
let name = CurrentValueSubject<String, Never>("ada")
let count = CurrentValueSubject<Int, Never>(1)
let tags = CurrentValueSubject<[String], Never>(["x"])
let pinned = CurrentValueSubject<Bool, Never>(false)
let year = CurrentValueSubject<Int, Never>(2026)
let id = CurrentValueSubject<Int, Never>(7)
let summary = DerivedProperty<String>.from(
    name.combineLatest(count, tags, pinned).eraseToAnyPublisher(),
    year.combineLatest(id).eraseToAnyPublisher(),
    { head, tail in
        "\(head.0.uppercased()):\(head.1 + 1):\(head.2.joined(separator: ",")):\(head.3):\(tail.0):\(tail.1)"
    }
)
```

Rust:

<!-- checked-snippet: langs/rust/tests/derived_property_recipe.rs#derived-six-sources -->

```rust
let name = ValueStream::new(String::from("ada"));
let count = ValueStream::new(1_i64);
let tags = ValueStream::new(Vec::from([String::from("x")]));
let pinned = ValueStream::new(false);
let year = ValueStream::new(2026_u32);
let id = ValueStream::new(7_u32);
let head = DerivedProperty::from_four(
    name.clone(),
    count.clone(),
    tags.clone(),
    pinned.clone(),
    |name, count, tags, pinned| (name, count, tags, pinned),
);
let summary = DerivedProperty::from_three(
    head.value_changes(),
    year.clone(),
    id.clone(),
    |(name, count, tags, pinned), year, id| {
        format!(
            "{}:{}:{}:{}:{}:{}",
            name.to_uppercase(),
            count + 1,
            tags.join(","),
            pinned,
            year,
            id
        )
    },
);
```

### 6.5.5.5. Reducer-Style Updates And Effects

Hub messages name the changed property only; they carry no action and no old
value. VMx ships no reducer type or store adapter (ADR-0389). For explicit
transitions, keep the state in one immutable model, change it only through a
pure reducer, and run I/O in effects whose results come back as actions:

<!-- checked-snippet: langs/typescript/tests/unit/reducerRecipe.test.ts#reducer -->

```typescript
interface NoteState {
  readonly text: string;
  readonly savedText: string;
  /** The id of the save in flight, or null. */
  readonly saving: number | null;
  readonly nextRequest: number;
  readonly error: string | null;
}

type NoteAction =
  | { readonly type: "edit"; readonly text: string }
  | { readonly type: "save" }
  | { readonly type: "saved"; readonly request: number; readonly text: string }
  | { readonly type: "saveFailed"; readonly request: number; readonly error: string };

type NoteEffect = { readonly type: "save"; readonly request: number; readonly text: string };

/** Pure: no I/O, no clock, and `state` is never changed. */
function reduceNote(state: NoteState, action: NoteAction): [NoteState, readonly NoteEffect[]] {
  switch (action.type) {
    case "edit":
      return action.text === state.text ? [state, []] : [{ ...state, text: action.text }, []];
    case "save": {
      if (state.saving !== null) return [state, []];
      const request = state.nextRequest;
      const effect: NoteEffect = { type: "save", request, text: state.text };
      return [{ ...state, saving: request, nextRequest: request + 1, error: null }, [effect]];
    }
    case "saved":
      // A result for another request is stale and changes nothing.
      if (action.request !== state.saving) return [state, []];
      return [{ ...state, saving: null, savedText: action.text }, []];
    case "saveFailed":
      if (action.request !== state.saving) return [state, []];
      return [{ ...state, saving: null, error: action.error }, []];
  }
}

/** Applies actions in order. The model publishes once per changed state. */
class ReducerVM<S, A, E> extends ComponentVMOf<S> {
  readonly #reduce: (state: S, action: A) => [S, readonly E[]];
  readonly #run: (effect: E, dispatch: (action: A) => void) => void;
  readonly #queue: A[] = [];
  #draining = false;

  constructor(options: {
    readonly name: string;
    readonly initial: S;
    readonly reduce: (state: S, action: A) => [S, readonly E[]];
    /** Starts an effect. Its result comes back as an action. */
    readonly run: (effect: E, dispatch: (action: A) => void) => void;
    readonly hub: IMessageHub;
    readonly dispatcher: IDispatcher;
  }) {
    super({ ...options, model: options.initial });
    this.#reduce = options.reduce;
    this.#run = options.run;
  }

  dispatch(action: A): void {
    if (this.#disposed()) return; // late results end here
    this.#queue.push(action);
    if (this.#draining) return; // a dispatch from a subscriber waits its turn
    this.#draining = true;
    try {
      for (let next = this.#queue.shift(); next !== undefined; next = this.#queue.shift()) {
        // A throwing reducer leaves the state as it was and drops the queue.
        const [state, effects] = this.#reduce(this.model, next);
        this.model = state; // ComponentVMOf publishes only when state !== model
        for (const effect of effects) {
          if (this.#disposed()) break;
          this.#run(effect, (result) => this.dispatch(result));
        }
        // A subscriber or an effect disposed the view-model: end the drain.
        if (this.#disposed()) this.#queue.length = 0;
      }
    } catch (error) {
      this.#queue.length = 0;
      throw error;
    } finally {
      this.#draining = false;
    }
  }

  /** A method call, so TypeScript does not narrow `status` inside the drain. */
  #disposed(): boolean {
    return this.status === ConstructionStatus.Disposed;
  }
}
```

<!-- checked-snippet: langs/typescript/tests/unit/reducerRecipe.test.ts#reducer-use -->

```typescript
const note = new ReducerVM({
  name: "note",
  initial: initialNote,
  reduce: reduceNote,
  // The effect runner owns I/O. Its result is an action with the request id.
  run: (effect, dispatch) => run(effect, dispatch),
  hub,
  dispatcher: NullDispatcher.INSTANCE,
});
```

- **Order.** Actions apply one at a time, in dispatch order. A dispatch from a
  subscriber or an effect waits in the queue.
- **Atomic.** A reducer that throws leaves the state unchanged, drops the
  queued actions and rethrows to the caller.
- **One publication per change.** A reducer that returns the same state object
  publishes nothing; `model` publishes only when the reference changes.
- **Stale and late results.** Each effect carries a request id, and a result
  for another id changes nothing. A result after disposal is dropped. A
  disposal during a drain ends it: no queued action applies and no effect
  starts.
- **No implicit history.** VMx records nothing and offers no undo. Keep
  history as explicit actions in the application.

This recipe runs as `langs/typescript/tests/unit/reducerRecipe.test.ts`.

### 6.5.5.6. Replaying A Recorded Session

VMx ships no replay facility, and the DevTools bridge ignores incoming
messages (ADR-0392). State that changes only through a pure reducer
(§6.5.5.5) replays without help. Record the actions the reducer accepts,
effect results included:

<!-- checked-snippet: langs/typescript/tests/unit/reducerRecipe.test.ts#replay-record -->

```typescript
// Record every action the reducer accepts, effect results included.
const recorded: NoteAction[] = [];
const recording = (state: NoteState, action: NoteAction): [NoteState, readonly NoteEffect[]] => {
  const result = reduceNote(state, action);
  recorded.push(action); // not reached when the reducer throws
  return result;
};
```

Pass `recording` as the view-model's `reduce`. To replay, fold the pure
reducer over the recording:

<!-- checked-snippet: langs/typescript/tests/unit/reducerRecipe.test.ts#replay -->

```typescript
// Replay folds the pure reducer over the recording. No effect runs, and the
// recorded results are actions, so no request is sent again.
const replay = (count: number): NoteState =>
  recorded.slice(0, count).reduce((state, action) => reduceNote(state, action)[0], initialNote);
```

- **No live work.** Replay runs no effect and executes no command. A recorded
  effect result is an action, so no request is sent again.
- **Any point.** `replay(n)` gives the state after the first `n` actions.
- **Determinism is the reducer's.** Read no clock and no random source in the
  reducer; pass such values inside actions.
- **Bounded and redacted by the application.** Keep the last N actions, or
  drop fields before you store a recording.
- **Games.** A lockstep game records its orders below the view-models and
  replays its simulation; commands only push orders.

This recipe runs as `langs/typescript/tests/unit/reducerRecipe.test.ts`.

### 6.5.5.7. Recomputing When An Input Is Not A Stream

A `DerivedProperty` recomputes only when a source emits; it has no recompute
method (ADR-0414). When an input is a plain value, add a refresh source and
push to it after the value changes:

<!-- checked-snippet: langs/typescript/tests/unit/propertyMessageRecipes.test.ts#derived-refresh -->

```typescript
// `taxRate` lives in a plain object, not in a stream.
const settings = { taxRate: 0.1 };
const net$ = new BehaviorSubject(100);
// A refresh source: push to it to recompute with current inputs.
const refresh$ = new BehaviorSubject<void>(undefined);
const gross = fromTwo(net$, refresh$, (net) => net * (1 + settings.taxRate));

settings.taxRate = 0.2;
refresh$.next(); // gross.value is now 120
```

- **Equal results are skipped** as usual. A refresh that gives the same value
  emits nothing on `valueChanged`.
- **Disposal.** `dispose()` releases the refresh source.
- **Rust.** Use `ValueStream::new(())` as the refresh source with
  `DerivedProperty::from_two`, and call `send(())` on it.
- **C#, Python and Swift.** Use a `BehaviorSubject` (C# `System.Reactive`,
  Python `reactivex`) or a `CurrentValueSubject<Void, Never>` (Swift) the same
  way.

For state registered with a view-model, use the registered computed
`invalidate()` of ADR-0234 instead; it lands with chapter 24.

### 6.5.5.8. Choice State

`ChoiceState` holds one value among a fixed list, for a segmented control or a
group of option cards (spec 14 §5, ADR-0449). `Select(value)` changes `Current`
and emits it once on `CurrentChanged`. It does nothing for the current value, for
a value outside the list, and for a value that `enabled` rejects. `Options` gives
one row for each value: its label, whether it is current or enabled, and whether
it stands directly before or after the current one. `SelectCommand` takes the
value as its parameter. The helper owns that command and disposes it.

The helper publishes nothing to a message hub. Its owner forwards
`currentChanged` to its own property names. The helper also does not observe what
`enabled` reads. So the owner raises the command and republishes the rows when
that input changes:

<!-- checked-snippet: langs/typescript/tests/unit/choiceStateRecipes.test.ts#choice-forwarder -->

```typescript
type Range = "day" | "week" | "month";

class ChartVM extends ComponentVMBase {
  #hasMonthData = false;
  readonly #range = this.own(
    new ChoiceState<Range>(["day", "week", "month"], {
      label: (range) => range.toUpperCase(),
      enabled: (range) => range !== "month" || this.#hasMonthData,
    }),
  );
  // The helper owns its command; the owner only re-exports it.
  readonly selectRange = this.#range.selectCommand;

  constructor(name: string, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name, hub, dispatcher });
    // The forwarder: the owner publishes its own property names (spec 14 rule 6).
    this.own(
      this.#range.currentChanged.subscribe(() => {
        this._notifyPropertyChanged("range");
        this._notifyPropertyChanged("rangeOptions");
      }),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get range(): Range {
    return this.#range.current;
  }

  get rangeOptions(): readonly ChoiceOption<Range>[] {
    return this.#range.options;
  }

  /** An input of `enabled` changed, and the helper does not observe it. */
  monthDataLoaded(): void {
    this.#hasMonthData = true;
    this.selectRange.raiseCanExecuteChanged();
    this._notifyPropertyChanged("rangeOptions");
  }
}
```

A view renders `rangeOptions` and binds each row to `selectRange` with the row's
`value`. For several selected values, use
[`SelectionSet`](builders-collections-tree-utilities.md). For one active key with
modal frames, use
[`DiscriminatorVM`](viewmodel-families/specialized/discriminator-vm.md).

### 6.5.5.9. Reading Inside A Batch

This section is about registered reactive state (ADR-0234), which lands with
chapter 24. A registered computed is announced when its value at the close of
the outermost batch differs from its last settled value. A value that changes
and changes back inside the batch is not announced (ADR-0485). A view that read
the value in between must read it again after the batch closes.

**A hub batch inside a list batch.** `title` is a computed over `rows.length`
and `filter`, `rows` has two items, and the view reads `title` when it is
announced:

```typescript
rows.withBatch(() => {
  hub.batch(() => {
    vm.filter = "x";
    rows.pop();
  }); // the hub delivers here: the view shows "1 rows x"
  rows.push("c"); // title is "2 rows x" again, and nothing is announced
});
```

Open the hub batch outside the list batch. The hub then delivers after the list
batch has closed, and the view shows `2 rows x`:

```typescript
hub.batch(() => {
  rows.withBatch(() => {
    vm.filter = "x";
    rows.pop();
    rows.push("c");
  });
});
```

**A direct read inside a list batch.** `contents` is a computed over `items`:

```python
with items.batch_update():
    items.append("a")
    shown = vm.contents  # ["a"]
    items.clear()
shown = vm.contents  # [], so read again after the batch
```

## 6.5.6. Cross-Language Surface

| Helper                    | Key surface                                                            |
| ------------------------- | ---------------------------------------------------------------------- |
| `SearchableState<TItem>`  | search term, filtered view, force-search                               |
| `ExpandableState`         | expanded flag, expand/collapse/toggle/set + commands                   |
| `ChoiceState<T>`          | values, current value, option rows, select + command                   |
| `DerivedProperty<TValue>` | value, value-changed, replaying values stream, optional write-back     |
| `DiscriminatorVM<TKey>`   | active key, modal depth, clear/open/close helpers                      |
| `FormVM<TM>`              | model, snapshot, dirty/valid state, approve/deny                       |
| `AsyncResourceVM<T>`      | state, load/reload/cancel commands, refresh/ensureLoaded/reset intents |

## 6.5.7. Example

The Notes Workspace examples combine several helpers inside one editor and one
status surface:

- `NoteFormVM` composes `FormVM`, `DiscriminatorVM`, and `SearchableState`
- status and action bars compose `DerivedProperty`
- tree-like consumers can compose `ExpandableState` with hierarchical nodes

That composition style is the norm in VMx.

## 6.5.8. Common Pitfalls

- Re-implementing reactive glue with hand-managed subscriptions instead of
  composing a helper.
- Forgetting to dispose helper-owned subscriptions.
- Mutating a search supplier without either providing a source-change signal or
  calling `search()` explicitly.
- Creating a second per-item registry instead of mapping
  `AggregateChangeStream` when member-property changes matter.
- Using `DerivedProperty` as an imperative setter shortcut instead of letting it
  stay source-driven.
- Treating `AsyncResourceVM` as a cache, transport client, or paging owner.
- Subclassing `AsyncResourceVM` to add behavior. Own it as a member instead,
  as §6.5.3 shows.
- Forgetting cleanup when the loaded value owns a handle or subscription.

## 6.5.9. Related Primitives

- [Capability Families](capability-families.md)
- [FormVM](viewmodel-families/specialized/form-vm.md)
- [DiscriminatorVM](viewmodel-families/specialized/discriminator-vm.md)
