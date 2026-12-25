# 7.3. Python

## 7.3.1. Snapshot

- Install and package status: see [Installation](../installation.md) and
  [Availability](../index.md#11-availability).
- Supported Python: 3.10 through 3.14; the package is `mypy --strict` clean.
  The free-threaded build of CPython 3.14 (`3.14t`) runs the full test suite in
  an advisory CI job; it is not yet supported.
- Notifications: the opt-in `vmx.notifications` subpackage
- Reactive primitive: `reactivex`
- Naming idiom: snake_case
- Hub delivery: see
  [Callback-Safe Transition Ordering](../architecture/lifecycle-messaging.md#542-callback-safe-transition-ordering)

## 7.3.2. What To Reach For

Python is the most direct fit when you want a typed but lightweight VM layer
for services, CLIs, TUIs, or desktop adapters without leaving idiomatic
dataclass and protocol-based code.

## 7.3.3. Serviced Collections

`ServicedObservableCollection[T]` exposes local
`on_collection_changed` events and optionally forwards the same change to a
hub:

```python
notes = ServicedObservableCollection[Note](hub)
notes.append(first)
notes.append(second)
removed = notes.remove_at(-1)      # negative list index is accepted
old = notes.replace(-1, revised)   # returns the former item
notes.append(second)
notes.move(0, len(notes) - 1)      # move indices are strict and nonnegative
notes.replace_all(server_snapshot) # one Reset
```

List-style `remove(value)` removes the first match, returns `None`, and raises
`ValueError` when missing. `remove_at` and `replace` accept normal negative
indices, return the removed or old item, and report a resolved nonnegative
message position. `move` rejects negative and out-of-range positions with
`IndexError`. Messages expose `index`, `old_index`, and `new_index`. The
[Serviced Mutation Contract](../primitives/builders-collections-tree-utilities.md#677-serviced-mutation-contract)
gives the shared rules for no-op cases, delivery order, and item ownership.

Use `ObservableList[T]` when you need batch scopes and the `Count` channel.

Use `KeyedServicedObservableCollection[TKey, T]` when the same sequence needs
captured-key lookup and upsert without snapshot scans:

```python
notes_by_id = KeyedServicedObservableCollection[str, Note](
    lambda note: note.id,
    hub,
)
notes_by_id.append(first)
note = notes_by_id.get(first.id)
added = notes_by_id.upsert(revised)  # False: Replace at the same position
removed = notes_by_id.delete(first.id)
```

`contains_key` tests membership. The type retains the full `MutableSequence`
integer and slice surface; slice assignment/deletion and `reverse()` validate
and commit atomically.

Mutating `id` does not rekey the membership. The
[Keyed Serviced Mutation Contract](../primitives/builders-collections-tree-utilities.md#678-keyed-serviced-mutation-contract)
gives the shared rules for captured keys, atomic failures, costs, and hub
delivery.

## 7.3.4. Imperative Engine Bridge

`subscribe_value` returns Reactivex's `DisposableBase` and uses `==` unless an
`equality=` callable is supplied:

```python
from reactivex.abc import DisposableBase

from vmx import subscribe_value


def apply_exposure(exposure: float, _previous_exposure: float) -> None:
    material.uniforms.exposure.value = exposure


exposure_subscription: DisposableBase = subscribe_value(
    camera_vm,
    lambda vm: vm.model.exposure,
    apply_exposure,
    fire_immediately=True,
)

# Host adapter disposal:
exposure_subscription.dispose()
```

The
[Imperative Selected-State Bridge](../primitives/services-messages-dispatching.md#666-imperative-selected-state-bridge)
gives the shared callback, reevaluation, and ownership rules.

## 7.3.5. Async Resource Operation Loops

`AsyncResourceVM.load_command.execute()` supports a synchronous caller with no
running event loop. VMx starts that operation on its shared daemon loop, records
the actual operation loop, and returns immediately. Later `cancel()` or
`dispose()` invalidates resource state synchronously, while the operation's
native asyncio signalling and callback registration run on that recorded loop.
Command settlement may follow the state change.

This loop-affinity bridge does not move state or cleanup notifications to a UI
scheduler; they keep their ordinary calling-context rules. For an
application-owned loop, stop admissions, cancel, and drain while the loop can
still run, then close it. VMx cannot finish pending tasks or force their
`finally` blocks after the loop is closed. Applications do not own or close the
VMx shared daemon loop. To run your own coroutine on that loop from synchronous
code, call `vmx.submit_background(coroutine)`; it returns a
`concurrent.futures.Future`
([Running Your Own Coroutine On The Shared Loop](../primitives/services-messages-dispatching.md#6693-running-your-own-coroutine-on-the-shared-loop)).
See the
[central scheduling and shutdown guidance](../primitives/services-messages-dispatching.md#669-python-asyncio-dispatcher-ownership)
and the [disposal contract](../primitives/disposal-contract.md).

## 7.3.6. Testing Support

`vmx.testing` gives Python tests the portable subset of the TypeScript testkit:

- `ManualDispatcher` queues foreground and background work until the test calls
  `flush_foreground()`, `flush_background()` or `flush_all()`. If a queued item
  raises, the flush stops and re-raises; items still queued run on the next flush.
  `queued_count`, `foreground_queued_count` and `background_queued_count` count the
  items that still wait. End a test that uses `ManualDispatcher` with
  `assert dispatcher.queued_count == 0`.
- `create_test_services()` returns a `TestServices` object: a new message hub and an
  immediate dispatcher. Call its `dispose()` when the test ends.
- `record_property_changes(hub, sender=..., property_name=...)` keeps the
  property-change messages a test asserts on. Read `records` or `property_names`.
- `record_collection_changes(hub, sender=..., actions=...)` does the same for
  collection changes. Read `records` or `actions`.

```python
from vmx.testing import create_test_services, record_property_changes

services = create_test_services()
recorder = record_property_changes(services.hub)
# ... act on a view-model that uses services.hub ...
assert "title" in recorder.property_names
recorder.dispose()
services.dispose()
```

The helpers are not re-exported from `vmx`. C#, Swift and Rust have no testkit; Rust and
Swift ship `ManualDispatcher` in the main library (ADR-0351).

## 7.3.7. Pointers

- Flavor README:
  [langs/python/README.md](../../../langs/python/README.md)
- Getting started guide:
  [Getting Started with VMx — Python](../getting-started/python.md)
- Example portfolio:
  [Examples overview](../examples/index.md)
- Flagship Notes Workspace:
  [Notes Workspace](../examples/notes-workspace.md)
- Textual recipe:
  [Textual Integration](../integration/textual.md)

## 7.3.8. Current Example Coverage

- Console: `examples/python/console/hello_vmx/`
- tkinter Todo app: `examples/python/tk/todo_app/`
- Textual inspector: `examples/python/textual/inspector/`
- Textual flagship: `examples/python/textual/notes_showcase/`
- NiceGUI web page over the flagship's view-models:
  `examples/python/nicegui/notes_showcase/`

The flagship and inspector are the fastest way to see the hub, lifecycle, and
tree helpers under a real host.

The Textual flagship loads each notebook's notes through a Python
`AsyncResourceVM`, in
`examples/python/textual/notes_showcase/src/notes_showcase/viewmodels/notes_view_vm.py`.
The NiceGUI page reuses that view-model. The tracked
[`langs/python/tests/unit/state/test_async_resource_threading.py`](../../../langs/python/tests/unit/state/test_async_resource_threading.py)
is the runnable coverage for caller-thread cancellation and disposal.

## 7.3.9. Subscriber Failure Logs

A stream-fed subscriber failure (spec/03 §3.6 rule 4) does not reach the code that
published the value. The library logs it instead, with a contract that a redaction
filter can rely on:

- The record is logged at level `ERROR` with `exc_info`, on a logger under the `vmx`
  namespace.
- The record carries the attribute `vmx_channel`, a stable name of the failing channel.
- The message text is not a stable interface. Match on `vmx_channel`, not on the text.

The channel names are `MessageHub.messages`, `DerivedProperty.value_changed`,
`DerivedProperty.values`, `DerivedProperty.transform`, `DerivedProperty.source`,
`SearchableState.filtered`, `SearchableState.filter`, `RelayCommand.can_execute_changed`,
`AsyncRelayCommand.can_execute_changed`, `AsyncRelayCommand.execution_start`,
`AsyncRelayCommand.when_idle`, `AsyncResourceVM.loading`, `FormVM.approve_admission`,
`DelayedTask.action`, `NotificationVM.decay_tick`, `NotificationVM.auto_dismiss`,
`ModalVM.dismissed`, `ChoiceState.current_changed` and
`ExpandableState.is_expanded_changed` (ADR-0279, ADR-0319).
`CompositeVM.collection_changed` and `GroupVM.collection_changed` record a deferred
batch `Reset` that failed after the operation that ended its membership transaction
failed (ADR-0408). The private reactive layer uses `ReactiveGraph`.

A filter on the `vmx` logger does not see records that a child logger, such as
`vmx.services.message_hub`, emits. Attach the filter to a handler instead, because a
handler sees every record that reaches it:

<!-- checked-snippet: langs/python/tests/unit/test_subscriber_failure_logging.py#vmx-failure-redaction -->

```python
class RedactVmxFailures(logging.Filter):
    def filter(self, record: logging.LogRecord) -> bool:
        channel = getattr(record, "vmx_channel", None)
        if channel is not None:
            error = record.exc_info[1] if record.exc_info else None
            record.msg, record.args = (
                "%s subscriber failed: %s",
                (channel, type(error).__name__),
            )
            record.exc_info = record.exc_text = None
        return True

handler.addFilter(RedactVmxFailures())  # a handler filter also sees vmx.* child loggers
```
