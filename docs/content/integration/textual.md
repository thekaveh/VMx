# 9.5. Textual Integration

Wire a `ComponentVMOf[M]` to a [Textual](https://textual.textualize.io/)
TUI widget through Textual's `reactive` descriptors.

## 9.5.1. Reactivity Primitive

Textual widgets re-render when a `reactive(...)` attribute changes. A VMx VM
reports its own changes on `property_changed`, an observable of snake_case
property names: a setter such as `model` publishes a `PropertyChangedMessage`
to the hub and then emits its name there, and every lifecycle transition
publishes a `ConstructionStatusChangedMessage` and then emits `status`. The hub
never carries a `PropertyChangedMessage` for `status`.

## 9.5.2. Mapping

| Textual                 | VMx                                                               |
| ----------------------- | ----------------------------------------------------------------- |
| `reactive("value")`     | `vm.property_changed` (VM-local names)                            |
| `Binding` + `action_*`  | `RelayCommand.execute()`                                          |
| `Binding` enabled state | `RelayCommand.can_execute_changed`, `check_action` returns `None` |
| `ListView` items        | `CompositeVM` children + `on_collection_changed`                  |
| `DataTable` rows        | a projection's items by key, selected by key                      |
| `post_message`          | thread-safe hand-off of a change to the App thread                |

## 9.5.3. Adapter Skeleton

The widget below is the exact module that the Textual Notes-Showcase tests run
on a live App (`examples/python/textual/notes_showcase/tests/views/`), including
a change made on a worker thread. The tests run on Textual 8.2.8, the version locked
in `examples/python/textual/notes_showcase/uv.lock`.

<!-- checked-snippet: examples/python/textual/notes_showcase/tests/views/textual_recipe.py -->

```python
from __future__ import annotations

from dataclasses import dataclass
from typing import ClassVar

from reactivex.abc import DisposableBase
from textual.app import RenderResult
from textual.binding import Binding, BindingType
from textual.message import Message as TextualMessage
from textual.reactive import reactive
from textual.widget import Widget
from vmx import ComponentVMOf, RelayCommand


@dataclass
class Note:
    title: str


class NoteWidget(Widget, can_focus=True):
    """Shows a borrowed note VM; whoever created the VM constructs and disposes it."""

    BINDINGS: ClassVar[list[BindingType]] = [Binding("s", "save", "Save")]

    title: reactive[str] = reactive("")
    status_text: reactive[str] = reactive("")

    class VmChanged(TextualMessage):
        """Carries one VM-local property change onto the App thread."""

        def __init__(self, property_name: str) -> None:
            super().__init__()
            self.property_name = property_name

    class CommandChanged(TextualMessage):
        """Carries one change of the save command's can-execute state onto the App thread."""

    def __init__(self, vm: ComponentVMOf[Note], save_command: RelayCommand) -> None:
        super().__init__()
        self._vm = vm
        self._save_command = save_command
        self._subscription: DisposableBase | None = None
        self._command_subscription: DisposableBase | None = None

    def on_mount(self) -> None:
        # `property_changed` is the VM-local stream: it carries `model`
        # assignments and every lifecycle `status` change, on the thread that
        # made the change. `post_message` is thread-safe and queues each change
        # for this widget on the App thread.
        self._subscription = self._vm.property_changed.subscribe(self._forward)
        self._command_subscription = self._save_command.can_execute_changed.subscribe(
            self._forward_command
        )
        # Read after subscribing, so a change in between is not lost.
        self._show("model")
        self._show("status")

    def _forward(self, property_name: str) -> None:
        self.post_message(self.VmChanged(property_name))

    def _forward_command(self, _: None) -> None:
        self.post_message(self.CommandChanged())

    def on_note_widget_vm_changed(self, message: NoteWidget.VmChanged) -> None:
        self._show(message.property_name)

    def on_note_widget_command_changed(self, message: NoteWidget.CommandChanged) -> None:
        self.refresh_bindings()

    def check_action(self, action: str, parameters: tuple[object, ...]) -> bool | None:
        # None greys the Save binding out in the footer while the command cannot run.
        if action == "save" and not self._save_command.can_execute():
            return None
        return True

    def _show(self, property_name: str) -> None:
        if property_name == "model":
            self.title = self._vm.model.title
        elif property_name == "status":
            self.status_text = self._vm.status.name

    def render(self) -> RenderResult:
        return f"{self.title} · {self.status_text}"

    def action_save(self) -> None:
        self._save_command.execute(None)

    def on_unmount(self) -> None:
        if self._subscription is not None:
            self._subscription.dispose()
            self._subscription = None
        if self._command_subscription is not None:
            self._command_subscription.dispose()
            self._command_subscription = None
```

- **One notification path.** Subscribe to `property_changed` only. Also
  handling the hub's `PropertyChangedMessage` notifies `model` twice, and the
  hub never carries `status`.
- **Current values at once.** `on_mount` subscribes, then reads the VM, so the
  first render shows the current title and status and a change made in between
  is not lost.
- **App thread only.** `property_changed` emits on the thread that made the
  change. `post_message` is thread-safe, so the widget reads the VM and assigns
  its reactive attributes only on the App thread. Each handled message shows
  the VM's current value, so a transient status such as `CONSTRUCTING` may be
  skipped when it is already over.
- **Borrowed lifetime.** `on_unmount` disposes the subscription and nothing
  else. The code that created the VM constructs and disposes it.

The Notes-Showcase property, text-area and selection bridges subscribe to
`property_changed`, and the command bridge subscribes to the command's
`can_execute_changed`. All four read the VM and write the widget on the App
thread.

A host that runs VMx work on its own threads owns that dispatcher and its
teardown. Follow the
[Python asyncio dispatcher ownership](../primitives/services-messages-dispatching.md#669-python-asyncio-dispatcher-ownership)
sequence. The Notes-Showcase `TextualDispatcher` is an example of such a host
dispatcher. It is in
`examples/python/textual/notes_showcase/src/notes_showcase/views/adapter/dispatcher.py`
and is not part of `vmx`.

## 9.5.4. Grids With DataTable

A `ListView` binds to a `CompositeVM` through its `on_collection_changed`
stream. A `DataTable` grid has a different
shape: its rows usually come from a paged or filtered projection, such as
`PagedComposition.items`, and its selection is a cursor coordinate rather than
a child VM. Textual also moves that cursor itself. `clear()` resets it, the
first row added is highlighted, and turning `show_cursor` on highlights again.
A binding that treats every highlight as a choice would select a row each time
the grid repaints.

The Textual Notes-Showcase adapter ships `bind_data_table` for this shape
(`examples/python/textual/notes_showcase/src/notes_showcase/views/adapter/data_table.py`).
It keys every row by a stable string and selects by that key:

- Moving the cursor to another row, by keys or a click, calls `select(key)`
  once. Enter, or a click on the highlighted row, selects that row as well, so
  a single-row table can still be chosen.
- Rebuilding the rows, Textual's own highlights, and a selection changed by the
  VM never call `select`.
- After each render the cursor rests on the selected key's row. If that row
  was removed or filtered out, no other row is selected until the operator
  acts.
- `changes` may emit on any thread. The bridge renders on the App thread, and
  disposing the binding removes its hooks from the table.

The grid below is the module that the Notes-Showcase tests run on a live App,
including a change made on a worker thread.

<!-- checked-snippet: examples/python/textual/notes_showcase/tests/views/data_table_recipe.py -->

```python
from __future__ import annotations

from dataclasses import dataclass

import reactivex as rx
from reactivex.abc import DisposableBase
from textual.widgets import DataTable
from vmx import ComponentVMOf, Message, MessageHub, ObservableList, PagedComposition, RxDispatcher

from notes_showcase.views.adapter import bind_data_table


@dataclass(frozen=True)
class Instance:
    id: str
    name: str
    status: str


class InstanceGrid:
    """A paged, filtered projection of instances; the selection is held by key."""

    def __init__(self, hub: MessageHub[Message], page_size: int = 0) -> None:
        dispatcher = RxDispatcher.immediate()
        self.instances: ObservableList[Instance] = ObservableList()
        self.filter = (
            ComponentVMOf[str].builder().name("filter").model("").services(hub, dispatcher).build()
        )
        self.selection = (
            ComponentVMOf[str | None]
            .builder()
            .name("selection")
            .model(None)
            .services(hub, dispatcher)
            .build()
        )
        self.page = PagedComposition(self._visible, page_size)
        # Every change to the list, one signal for each. "Count" is not sufficient:
        # a replace and a same-length replace_all keep the count, so they send no "Count".
        list_changes = self.instances.on_collection_changed
        # A factory source sends no change signal, so the page index is not
        # re-clamped when the rows shrink. Re-clamp it here. The table renders
        # later on the App loop, so it reads the re-clamped page.
        self._reclamp = rx.merge(list_changes, self.filter.property_changed).subscribe(
            lambda _: self._reclamp_page()
        )
        # Everything that can change the visible rows or the selection.
        self.changes = rx.merge(
            list_changes,
            self.filter.property_changed,
            self.page.on_property_changed,
            self.selection.property_changed,
        )
        self.filter.construct()
        self.selection.construct()

    def _visible(self) -> list[Instance]:
        return [instance for instance in self.instances if self.filter.model in instance.name]

    def _reclamp_page(self) -> None:
        # Refresh re-reads the rows and clamps the index to the new page count.
        self.page.refresh()

    def select(self, key: str) -> None:
        self.selection.model = key

    def dispose(self) -> None:
        self._reclamp.dispose()
        self.page.dispose()
        self.filter.dispose()
        self.selection.dispose()
        self.instances.dispose()


class InstanceTable(DataTable[str]):
    """Shows a borrowed grid; whoever created the grid disposes it."""

    def __init__(self, grid: InstanceGrid) -> None:
        super().__init__(cursor_type="row")
        self._grid = grid
        self._binding: DisposableBase | None = None

    def on_mount(self) -> None:
        self.add_columns("Name", "Status")
        # Rows are keyed by instance id. Moving the cursor to a row, or
        # pressing Enter on it, selects that key; rebuilding the rows never does.
        self._binding = bind_data_table(
            self,
            rows=lambda: self._grid.page.items,
            key=lambda instance: instance.id,
            cells=lambda instance: (instance.name, instance.status),
            selected_key=lambda: self._grid.selection.model,
            select=self._grid.select,
            changes=self._grid.changes,
        )

    def on_unmount(self) -> None:
        if self._binding is not None:
            self._binding.dispose()
            self._binding = None
```

`changes` merges every stream that can change the rows or the selection:
the source list, the filter, the page, and the selection itself.

The grid does not use the list's `"Count"` signal. The list sends `"Count"`
only when the count changes, so a `replace` sends none. A same-length
[`replace_all`](../primitives/builders-collections-tree-utilities.md#679-observablelist-whole-list-refresh)
also sends none. The grid subscribes to `on_collection_changed` instead. That
signal comes once for each change, including a `replace` and a same-length
`replace_all`, and the grid re-clamps the page on it.

## 9.5.5. Fuller Example

- [`examples/python/textual/inspector/`](../../../examples/python/textual/inspector/) —
  a Textual viewer for any VMx tree. It subscribes to the hub, which is the correct
  tool when one view must observe every VM's messages, such as this tool. A widget
  that follows one VM subscribes to that VM's `property_changed` instead (§9.5.3).
- [`examples/python/textual/notes_showcase/`](../../../examples/python/textual/notes_showcase/) —
  the Notes-Showcase Textual flagship: full `WorkspaceVM` and `ThemeVM` with
  `bind_property` / `bind_command` helpers and the `bind_data_table` grid
  bridge.

## 9.5.6. Release Bindings At Unmount

The widgets of §9.5.3 and §9.5.4 dispose their bindings in a hand-written
`on_unmount`. A widget that forgets this leaves each VM with a reference to a
dead widget. With the mixin below, for example
`class StatusBarView(BindingOwner, Horizontal)`, the widget passes each binding
to `hold` in `on_mount`, and the mixin disposes them at unmount, even when the
widget defines its own `on_unmount`. A binding that arrives after unmount, for
example from a task that finishes late, is disposed at once.

<!-- checked-snippet: examples/python/textual/notes_showcase/src/notes_showcase/views/adapter/lifetime.py#binding-owner -->

```python
class BindingOwner:
    """Mix into a Textual widget: the bindings it holds are disposed at unmount.

    Call ``hold`` in ``on_mount``, which runs again when the widget is mounted again.

    Textual calls the ``_on_unmount`` handler of every class in the widget's
    MRO, so a subclass may define its own ``on_unmount`` without calling
    ``super()``. ``event.prevent_default()`` in that handler skips the disposal.
    """

    _vm_bindings: CompositeDisposable | None = None

    def hold(self, *bindings: DisposableBase) -> None:
        """Keeps each binding until this widget unmounts; after that, disposes it at once."""
        held = self._vm_bindings
        if held is None or (held.is_disposed and cast(Widget, self).is_attached):
            held = self._vm_bindings = CompositeDisposable()  # first mount, or mounted again
        for binding in bindings:
            held.add(binding)  # a disposed set disposes what is added to it

    def _on_unmount(self) -> None:
        if self._vm_bindings is None:
            self._vm_bindings = CompositeDisposable()
        self._vm_bindings.dispose()
```

VMx publishes no Textual package
([ADR-0437](../../../spec/ADRs/0437-no-textual-adapter-package-yet.md)). Copy this
class and the imports of its module,
`examples/python/textual/notes_showcase/src/notes_showcase/views/adapter/lifetime.py`,
into the application.
