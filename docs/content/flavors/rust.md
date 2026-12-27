# 7.6. Rust

Rust is the fifth VMx source flavor. It lives under `langs/rust/` as the
`vmx-rs` Cargo package while exposing the crate namespace `vmx`.

## 7.6.1. Status

- Package: `vmx-rs`, imported as the crate `vmx`; it ships the repository's
  Apache-2.0 text
- Version: `vmx-rs` 0.37.0 implements spec 3.30.0; the MSRV is Rust 1.88
- Publication status: not published on crates.io
- Reactive primitive: VMx-owned hot-stream facade (ADR-0103)
- Cargo features: `notifications`, on by default, builds the notification
  sub-package; `default-features = false` builds the core only (ADR-0211)
- Naming: Rust type names such as `ComponentVm`, snake_case methods such as
  `construct()` and `dispose()`
- Conformance: behavioral Rust tests cover every library ID. Rust has no UI
  scenario suite for the THEME IDs.
- Known gaps: the public surface and some behaviors are not fully aligned with
  the other flavors. The current items are:
  - Recorded difference: a container stays transient until its background
    children settle. A failed background child that rolls the container back
    is reported on `background_errors()`, a Rust container surface. The other
    flavors route that failure through their background-hook error path.
    The ledger's section "Recorded Difference: Background Child Settle" has the
    details.
  - Retained idioms: message sender identity uses the `sender_id` and
    `sender_name` fields (ADR-0120), `HierarchicalVm<M, N>` takes node data
    in place of a subclass (ADR-0202), and view-models take the concrete
    `MessageHub`, with no hub trait (ADR-0318).
  - The [Rust parity ledger](../../maintenance/2026-07-16-rust-capability-parity.md)
    records the evidence and the closed items.

For hub delivery and callback ordering, see
[Callback-Safe Transition Ordering](../architecture/lifecycle-messaging.md#542-callback-safe-transition-ordering).

## 7.6.2. Runtime Behavior

- Hub retention: a `MessageHub` keeps no delivered message.
  `record(capacity)` returns a bounded `MessageRecorder` for tests and
  diagnostics. The deprecated `history()` is always empty (ADR-0141).
- Property notifications: `notify_property_changed` publishes to the hub and
  then to the per-instance `property_changed` stream.
- Hint surfaces: `hint()` is immutable fixed metadata. `modeled_hint()` is
  recomputed from the model and publishes `modeled_hint` changes.
- Async commands: `AsyncRelayCommand::builder()` returns a builder. Its `task`,
  `predicate`, `trigger`, and `throw_on_cancel` methods set the task, the
  predicate, the additive triggers, and the cancellation mode, and `build`
  returns the `AsyncRelayCommand`. That command's `error_stream()` carries its
  fire-and-forget failures.
- Completion handles: `AsyncValue<T>` is an executor-neutral `Future` with a
  blocking `wait()`. When a `map` or `and_then` callback panics, the returned
  handle settles as panicked. `wait()` and `.await` re-raise the panic, and
  `wait_result()` returns an `AsyncValuePanic`, so no waiter hangs (ADR-0138).
- Async resources: `AsyncResourceVm<T, D>` accepts the shared hub and
  dispatcher and implements the ordinary component and node contract. It keeps
  resource phase in `resource_status()` / `state().status()`, independently of
  lifecycle status.

## 7.6.3. Background Lifecycle And Threading

`Dispatcher` has paired foreground and background closure channels.
`NullDispatcher` and `ImmediateDispatcher` run both channels inline.
`DefaultDispatcher` supplies dedicated foreground and background workers. A host
dispatcher can target its foreground channel at the UI event loop.

Component and read-only component builders opt into background lifecycle work
with `.background(true)`:

```rust
use vmx::{ComponentVm, DefaultDispatcher, MessageHub, ValueSubscription, VmxResult};

fn start_in_background(
) -> VmxResult<(ComponentVm<(), DefaultDispatcher>, ValueSubscription)> {
    let vm = ComponentVm::builder()
        .name("loader")
        .background(true)
        .services(MessageHub::new(), DefaultDispatcher::new())
        .build()?;

    let errors = vm.background_errors().subscribe(|error| {
        eprintln!("background lifecycle failed: {error}");
    });
    vm.construct()?; // admits Constructing; completion is fire-and-forget
    Ok((vm, errors)) // host retains both for the active lifetime
}
```

Background mode applies only to standalone construct and destruct hooks. The
terminal state and its publication return to the foreground. Hook failures
arrive on the event-only hot `background_errors()` stream. `reconstruct()` and
its command complete their two-phase transition synchronously. Rejected
foreground or background scheduling restores lifecycle admission.

Containers stay Constructing or Destructing until their background children
settle. Thus a container `construct`, `destruct`, or `reconstruct` call can
return `Ok` while the container is still transient. A child failure rolls the
container back and arrives on the container's `background_errors()` stream.

A container destruct that joins a child destruct another thread started
(ADR-0227) returns `Ok` when that destruct is still in flight at the join. If
that destruct then fails, the container rolls back to `Constructed`, and
`background_errors()` reports the child's settle. A failure the walk learns of
before its call returns is returned from the call instead. A refusal from the
inline dispose cascade (spec/02 §7.2) is not joined, and it keeps its error.

Wrapper nodes implement `VmNode` with `vmx::delegate_vm_node!(Wrapper => field)`, which
forwards every method, including `when_lifecycle_settled`. If a node does
not forward it, the container watches its own message hub instead (ADR-0205):

- The container waits for a node that it started when the hub delivered or
  queued the node's Constructing or Destructing status before the start call
  returned. If that node then settles at another status, the container rolls
  back.
- Otherwise, for example when the node publishes on another hub, the container
  accepts the node while it is still in flight. Thus the container never waits
  without limit.

An admitted `AsyncRelayCommand` execution runs on one worker thread, and a
rejected `execute()` starts none. A rejected `execute_async()` still returns a
`JoinHandle` that completes with `Ok(())` from a short-lived thread. An
`AsyncResourceVm` load runs its loader on its own worker. The thread that awaits
the load blocks, without polling, until the loader reports or the load is
cancelled (ADR-0140).

Delayed work does not use `Dispatcher`. It runs on an injected `Scheduler`:
`SystemScheduler` in real time, or `VirtualTimeScheduler` in tests, where the
test advances the clock. `DelayedTask` holds at most one delayed action on a
scheduler, and disposal cancels it. These types use a scheduler by default:

- `SearchableState` debounces term changes, 1 second by default. The
  `filtered` message arrives on the scheduler's thread. A zero debounce keeps
  the immediate message.
- `NotificationVm` and `ConfirmationVm` expire in real time on
  `SystemScheduler`. To control the clock in a test, pass a
  `VirtualTimeScheduler` through `with_scheduler` and advance it.

[Delayed Work By Flavor](../primitives/state-reactive-helpers.md#6532-delayed-work-by-flavor)
gives the full contract.

### 7.6.3.1. Threads VMx Starts

The crate has no async runtime dependency and ships no executor bridge
([ADR-0384](../../../spec/ADRs/0384-no-rust-executor-bridge.md)). An application
that runs its own executor keeps VMx work off library threads with the seams in
this table. The last two rows have no seam.

| Thread                                | Started by                                                                                                                                                                                                         | How to avoid it                                                                                                                                                            |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `vmx-foreground` and `vmx-background` | `DefaultDispatcher::new()`                                                                                                                                                                                         | Pass `NullDispatcher`, `ImmediateDispatcher`, `ManualDispatcher` (the host calls `drain` from its own loop), or the application's own `Dispatcher` type                    |
| `vmx-timer`                           | The first delayed action on a `SystemScheduler`: the `SearchableState` debounce, `NotificationVm` and `ConfirmationVm` expiry, and a `DelayedTask` built on it                                                     | Pass the application's own `Scheduler` type to `SearchableState::with_scheduler`, `NotificationVm::with_scheduler`, `ConfirmationVm::with_scheduler` or `DelayedTask::new` |
| Unnamed per-run workers               | `AsyncRelayCommand::execute`, `execute_async` and its `Command::as_async` entry point, the continuation of a `ConfirmationDecoratorCommand`, and each `AsyncResourceVm` load, reload, refresh or ensure-loaded run | None. This is a known limit                                                                                                                                                |
| One unnamed thread on a panic path    | A child start that unwinds from a panic while a container walk waits for it                                                                                                                                        | None. It starts only while a panic unwinds                                                                                                                                 |

## 7.6.4. Fixed Aggregates

`AggregateVm1` through `AggregateVm6` expose immutable builders whose required
component factories run at construct time. Typed `component_1` through
`component_6` accessors return `None` before construction and the populated
component afterward:

```rust
let aggregate = AggregateVm2::<ComponentVm, ComponentVm>::builder()
    .name("workspace")
    .hint("Two fixed child surfaces")
    .services(MessageHub::new(), NullDispatcher::new())
    .component_1(|| ComponentVm::new("navigation"))
    .component_2(|| ComponentVm::new("content"))
    .build()?;

assert!(aggregate.component_1().is_none());
aggregate.construct()?;
assert!(aggregate.component_1().is_some());
```

Factories are all evaluated and ownership-validated before any previous slot
changes. Failed validation preserves the prior slots and parent links;
reconstruction invokes the factories again and disposes replaced children.

## 7.6.5. Serviced Collections

Rust's `ServicedObservableCollection<T>` is distinct from `ObservableList<T>`.
It owns an always-present local `MessageStream` and may also forward to an
external hub:

```rust
let notes = ServicedObservableCollection::with_hub(owner_id, hub.clone());
let local = notes.collection_changed();
let subscription = local.subscribe(|message| render(message));

notes.push(first);
notes.push(second);
let old = notes.replace(0, revised)?;
notes.move_item(0, notes.len() - 1)?;     // one Move locally, then externally
notes.replace_all(server_snapshot);       // one Reset
```

`remove` removes the first equal value and returns `false` when absent.
`remove_at` and `replace` return the removed or old item. `usize` indices make
negative positions unrepresentable, and out-of-range indexed operations fail
atomically with `VmxResult`. Same-index move, empty clear, and empty-to-empty
replacement are no-ops.

Rust messages carry the action, optional old and new positions, sender ID, and
property name. They carry no legacy `index` and no typed item payload. Use
`ObservableList<T>` for granular streams, batching, and `Count` notifications.
`ObservableList::new(owner_id)` has no hub, and `with_hub(owner_id, hub)` also
publishes to a hub. Its `collection_changed()` returns a `MessageStream` that fires
once for each effective change, after the granular event and before `Count`.
Its `item_added()`, `item_removed()`, and `item_replaced()`
streams carry typed payloads, `reset()` carries no payload, and
`property_changed()` sends `Count` after each granular event that changed the
count:

```rust
let list = ObservableList::new(owner_id);
let added = list.item_added().subscribe(|event| render_row(&event.item, event.index));
list.push(first.clone());
assert!(list.remove(&first)); // first equal item; sends ItemRemoved
```

`ObservableMultiDictionary::new(owner_id)` also takes no hub. Its
`collection_changed()` stream receives each change before the hub, and
`keys1()` and `keys2()` return live, read-only `ReadOnlyObservableList` views.
`ObservableDictionary<K, V>` is the single-key dictionary. Its constructor,
`ObservableDictionary::new(owner_id, hub)`, takes a hub, unlike the
multi-dictionary constructor above.
Both dictionaries find keys through a hash index, so a lookup makes O(1) key
comparisons on average. `CompositeVm`, `GroupVm`, and `ModeledCompositeVm`
expose their children's local stream as `collection_changed()` (ADR-0208).

The caller owns the subscription. Membership retains an item as an ordinary
Rust value but does not transfer lifecycle ownership. The
[Serviced Mutation Contract](../primitives/builders-collections-tree-utilities.md#677-serviced-mutation-contract)
gives the shared rules for no-op cases, delivery order, and item ownership.

`KeyedServicedObservableCollection<K,T>` adds captured-key access while
preserving that ordered surface. Rust keeps positional `get(usize)` and names
the keyed operation `get_by_key(&K)` because methods cannot be overloaded:

```rust
let notes_by_id = KeyedServicedObservableCollection::with_hub(
    owner_id,
    hub.clone(),
    |note: &Note| Ok(note.id.clone()),
);
notes_by_id.push(first)?;
let note = notes_by_id.get_by_key(&first_id);
let added = notes_by_id.upsert(revised)?; // false: Replace at stable position
let removed = notes_by_id.remove_key(&first_id); // Option<Note>
```

Without an external hub, construct it with `new(owner_id, key_of)`.
`contains_key` tests membership. Keys require `Eq + Hash + Send`, not `Clone`.
Projector and duplicate-key failures are atomic `VmxResult` failures.

The
[Keyed Serviced Mutation Contract](../primitives/builders-collections-tree-utilities.md#678-keyed-serviced-mutation-contract)
gives the shared rules for captured keys, costs, and hub delivery.

## 7.6.6. Imperative Engine Bridge

Rust expresses the fixed source as `hub + sender_id`. Every message variant
also carries the diagnostic `sender_name`; `Message::sender_name()` reads it
without a match on the concrete variant. `subscribe_value` returns
VMx's `Subscription`; `SubscribeValueOptions::default()` uses `PartialEq`, while
`SubscribeValueOptions::with_equality(...)` accepts custom equality without
that bound:

```rust
use vmx::{SubscribeValueOptions, Subscription};

let selector_vm = camera_vm.clone();
let material_for_subscription = material.clone();
let exposure_subscription: Subscription = hub.subscribe_value(
    camera_vm.id(),
    move || selector_vm.model().exposure,
    move |exposure, _previous_exposure| {
        material_for_subscription.set_exposure(exposure);
    },
    SubscribeValueOptions::default().fire_immediately(true),
);

// Host adapter disposal:
exposure_subscription.dispose();
```

The callback receives `(current, previous)` by value. The selector reevaluates
after every property message that carries this fixed sender ID. The
[Imperative Selected-State Bridge](../primitives/services-messages-dispatching.md#666-imperative-selected-state-bridge)
gives the shared callback and ownership rules.

## 7.6.7. Nested Command Execution

A command can be executed again from inside its own execution: from its
action, from a `can_execute_changed` handler, or from a hub subscriber it
triggers. As in the other flavors, the nested call evaluates `can_execute` when
it is made and, if admitted, runs before the outer `execute` returns; it never
deadlocks. Built-in commands, such as FormVM's approve and deny and the
component, CRUD, notification, and async-resource commands, run the nested
call inline.

A command built from a user `FnMut` action (`RelayCommand::new` or the
builder's `action`) cannot run that action while it is already running. Thus
VMx defers an admitted nested call on the same thread. The deferred call runs
after the current action returns and before the outermost `execute` returns,
in the order that inline recursion would give.

A call from another thread waits for the running action. A deferred call does
not run once the command is disposed, and a panicking action drops the calls
deferred during it.

## 7.6.8. Local Use

Add the `vmx-rs` crate as [Installation](../installation.md) shows. This
program confirms that the crate builds and runs:

```rust
use vmx::{Command, ComponentVm, MessageHub, NullDispatcher, RelayCommand, VmxResult};

fn main() -> VmxResult<()> {
    let hub = MessageHub::new();
    let dispatcher = NullDispatcher::new();
    let vm = ComponentVm::with_services("hello-rust", hub, dispatcher);

    vm.construct()?;
    RelayCommand::new(|| println!("Hello from VMx Rust")).execute();
    vm.dispose()
}
```

## 7.6.9. Development

Run these commands from the repository root.

```bash
cargo fmt --manifest-path langs/rust/Cargo.toml -- --check
cargo clippy --locked --manifest-path langs/rust/Cargo.toml --all-targets --all-features -- -D warnings
cargo test --locked --manifest-path langs/rust/Cargo.toml --all-features
# Default features: the test seams are compiled out.
cargo clippy --locked --manifest-path langs/rust/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path langs/rust/Cargo.toml
cargo run --locked --manifest-path examples/rust/console/hello-vmx/Cargo.toml
cargo test --locked --manifest-path examples/rust/tui/notes-showcase/Cargo.toml
cargo run --locked --manifest-path examples/rust/tui/notes-showcase/Cargo.toml -- --smoke
```

CI also gates library coverage; see
[Coverage Floors](../contributing-releases.md#1133-coverage-floors).

## 7.6.10. Showcase

The Ratatui Notes Showcase is at `examples/rust/tui/notes-showcase/`. The host
is only a renderer and input adapter. VMx view models own notebook selection,
search and filtering, page state, form validation, save and revert operations,
global token search, notifications, and edit/preview mode.

See [Rust TUI Notes Showcase](../examples/rust-tui-notes-showcase.md) for the
VM-layer diagram and run commands.

Use [ADR-0080](../../../spec/ADRs/0080-rust-flavor-feasibility.md)
for the adoption decision and [ADR-0081](../../../spec/ADRs/0081-rust-full-parity-cutover.md)
for the full-conformance cutover.

## 7.6.11. Pointers

- Flavor README:
  [langs/rust/README.md](../../../langs/rust/README.md)
- Getting started guide:
  [Getting Started with VMx — Rust](../getting-started/rust.md)
- Example portfolio:
  [Examples overview](../examples/index.md)
- Rust TUI showcase:
  [Rust TUI Notes Showcase](../examples/rust-tui-notes-showcase.md)
- Host wiring routes:
  [Integration Recipes](../integration/index.md)
