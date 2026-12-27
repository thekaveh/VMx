"""Library operations of the classes that are no view-model, inside frames (R5.7, R16.7).

With the internal switch on, a mutation of a collection, a form, a command or
another library object raises ``ReactiveWriteError`` inside a computed getter
before it changes anything, and the computed enters error state. In any other
frame it runs untracked. Queries stay transparent. A command execution follows
the same rule, but it is no library write: the writes of its task are announced
as they happen (R15.2). The two ``execute_async()`` are coroutine functions, so a
call inside a getter only makes a coroutine.
"""

from __future__ import annotations

import asyncio
from collections.abc import Callable, Coroutine, MutableSequence
from functools import partial
from typing import Any

import pytest
from reactivex.subject import BehaviorSubject

from tests.unit.reactive.library_support import (
    form_state,
    make_form,
    make_notification,
    make_pages,
    make_rows,
    make_searchable,
    make_token_pager,
    make_tree,
    pager_state,
    saved,
    token_state,
    view_state,
)
from tests.unit.reactive.native_support import Mirror, messages, probe
from tests.unit.reactive.support import GraphVM, RecordingFrame, StubEffect
from vmx._reactive.errors import ReactiveWriteError
from vmx._reactive.graph import run_frame
from vmx.capabilities.choice_state import ChoiceState
from vmx.capabilities.expandable_state import ExpandableState
from vmx.capabilities.searchable_state import SearchableState
from vmx.collections.change_set import ChangeSet
from vmx.collections.keyed_serviced_observable_collection import KeyedServicedObservableCollection
from vmx.collections.observable_dictionary import ObservableDictionary
from vmx.collections.observable_list import ObservableList
from vmx.collections.paged_composition import PagedComposition
from vmx.collections.selection_set import SelectionSet
from vmx.collections.serviced_observable_collection import ServicedObservableCollection
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.commands.composite_command import CompositeCommand
from vmx.commands.confirmation_decorator_command import ConfirmationDecoratorCommand
from vmx.commands.decorator_command import DecoratorCommand
from vmx.commands.relay_command import RelayCommand, RelayCommandOf
from vmx.composites.filtered_composite_vm import FilteredCompositeVM
from vmx.composites.scored_filtered_composite_vm import ScoredFilteredCompositeVM
from vmx.dialogs.modal_vm import ModalVM
from vmx.forms.form_vm import FormVM
from vmx.notifications.confirmation_vm import ConfirmationVM
from vmx.notifications.notification_vm import NotificationVM
from vmx.properties.derived import from_one
from vmx.services.message_hub import MessageHub
from vmx.state.discriminator_vm import DiscriminatorVM

pytestmark = pytest.mark.usefixtures("native_tracking")

#: A read of the state that the operations would change, and the operations by name.
Case = tuple[Callable[[], Any], dict[str, Callable[[], object]]]


def refuses(read: Callable[[], Any], operations: dict[str, Callable[[], object]]) -> None:
    """Each operation raises inside a computed and changes nothing."""
    for name, operation in operations.items():
        before = read()
        computed = probe(MessageHub(), operation, name)
        with pytest.raises(ReactiveWriteError):
            _ = computed.value
        assert read() == before, name


def _expandable_state() -> Case:
    collapsed, expanded = ExpandableState(), ExpandableState(True)
    return lambda: (collapsed.is_expanded, expanded.is_expanded), {
        "expand": collapsed.expand,
        "collapse": expanded.collapse,
        "toggle_expansion": collapsed.toggle_expansion,
        "set_expanded": lambda: collapsed.set_expanded(True),
        "dispose": collapsed.dispose,
    }


def _discriminator_vm() -> Case:
    state = DiscriminatorVM("a")
    state.modal_open("m")
    return lambda: (state.active_key, state.modal_depth), {
        "set_active_key": lambda: state.set_active_key("b"),
        "modal_open": lambda: state.modal_open("m2"),
        "modal_close": state.modal_close,
        "clear_modals": state.clear_modals,
        "dispose": state.dispose,
    }


def _form_vm() -> Case:
    saved: list[int] = []

    async def persist(model: int) -> None:
        saved.append(model)

    form = make_form(persister=persist)
    form.set_model(2)

    def drive(coroutine: Coroutine[Any, Any, object]) -> None:
        # A getter can only step a coroutine; the first step is refused.
        try:
            coroutine.send(None)
        finally:
            coroutine.close()

    return lambda: (form_state(form), list(saved)), {
        "set_model": lambda: form.set_model(3),
        "reset": lambda: form.reset(3),
        "deny": form.deny_command.execute,
        "approve": form.approve_command.execute,
        "approve_async": lambda: drive(form.approve_async()),
        "try_approve_async": lambda: drive(form.try_approve_async()),
        "dispose": form.dispose,
    }


def _derived_property() -> Case:
    source = BehaviorSubject(1)
    written: list[int] = []
    derived = from_one(
        source, lambda value: value, can_set=lambda _value: True, set_action=written.append
    )
    return lambda: (derived.value, list(written)), {
        "set_value": lambda: derived.set_value(2),
        "dispose": derived.dispose,
    }


def _searchable_state() -> Case:
    search = make_searchable()
    snapshots: list[list[str]] = []
    search.filtered.subscribe(snapshots.append)
    return lambda: (search.search_term, len(snapshots)), {
        "search_term": lambda: setattr(search, "search_term", "o"),
        "search": search.search,
        "dispose": search.dispose,
    }


def _paged_composition() -> Case:
    pager = PagedComposition(list(range(9)), 2)
    pager.move_to_next_page()
    names: list[str] = []
    pager.on_property_changed.subscribe(names.append)
    return lambda: (pager_state(pager), list(names)), {
        "page_size": lambda: setattr(pager, "page_size", 3),
        "current_page_index": lambda: setattr(pager, "current_page_index", 0),
        "move_to_first_page": pager.move_to_first_page,
        "move_to_previous_page": pager.move_to_previous_page,
        "move_to_next_page": pager.move_to_next_page,
        "move_to_last_page": pager.move_to_last_page,
        "refresh": pager.refresh,
        "move_to_next_page_command": pager.move_to_next_page_command.execute,
        "dispose": pager.dispose,
    }


def _token_paged_composition() -> Case:
    pager = make_token_pager(make_pages())
    return lambda: (token_state(pager), pager._disposed), {
        "load_more_command": pager.load_more_command.execute,
        "refresh_command": pager.refresh_command.execute,
        "restore": lambda: pager.restore(["z"], 9),
        "reset": pager.reset,
        "dispose": pager.dispose,
    }


def _sequence_operations(items: Any) -> dict[str, Callable[[], object]]:
    return {
        "append": lambda: items.append("n"),
        "insert": lambda: items.insert(0, "n"),
        "extend": lambda: items.extend(["n"]),
        "__iadd__": lambda: items.__iadd__(["n"]),
        "__setitem__": lambda: items.__setitem__(0, "n"),
        "__setitem__ slice": lambda: items.__setitem__(slice(0, 1), ["n"]),
        "__delitem__": lambda: items.__delitem__(0),
        "__delitem__ slice": lambda: items.__delitem__(slice(0, 1)),
        "replace": lambda: items.replace(0, "n"),
        "replace_all": lambda: items.replace_all(["n"]),
        "remove": lambda: items.remove("a"),
        "remove_at": lambda: items.remove_at(0),
        "pop": lambda: items.pop(),
        "move": lambda: items.move(0, 1),
        "reverse": items.reverse,
        "clear": items.clear,
    }


def _serviced_observable_collection() -> Case:
    items: ServicedObservableCollection[str] = ServicedObservableCollection()
    items.extend(["a", "b"])
    return items.snapshot, _sequence_operations(items)


def _keyed_serviced_observable_collection() -> Case:
    projected: list[str] = []

    def key_of(item: str) -> str:
        projected.append(item)
        return item.lower()

    items: KeyedServicedObservableCollection[str, str] = KeyedServicedObservableCollection(key_of)
    items.extend(["a", "b"])
    return lambda: (items.snapshot(), len(projected)), {
        **_sequence_operations(items),
        "upsert": lambda: items.upsert("A"),
        "delete": lambda: items.delete("a"),
    }


def _observable_list() -> Case:
    items: ObservableList[str] = ObservableList()
    items.replace_all(["a", "b"])

    def batch() -> None:
        with items.batch_update():
            raise AssertionError("the batch is refused")

    return lambda: list(items), {
        "add": lambda: items.add("n"),
        "append": lambda: items.append("n"),
        "insert": lambda: items.insert(0, "n"),
        "remove": lambda: items.remove("a"),
        "remove_at": lambda: items.remove_at(0),
        "replace": lambda: items.replace(0, "n"),
        "replace_all": lambda: items.replace_all(["n"]),
        "clear": items.clear,
        "batch_update": batch,
        "dispose": items.dispose,
    }


def _observable_dictionary() -> Case:
    entries: ObservableDictionary[str, int, str] = ObservableDictionary()
    entries.add("a", 1, "one")
    return lambda: (list(entries), list(entries.keys1), list(entries.keys2)), {
        "add": lambda: entries.add("b", 2, "two"),
        "__setitem__": lambda: entries.__setitem__(("a", 1), "ONE"),
        "remove": lambda: entries.remove("a", 1),
        "__delitem__": lambda: entries.__delitem__(("a", 1)),
        "clear": entries.clear,
        "dispose": entries.dispose,
    }


def _selection_set() -> Case:
    selection: SelectionSet[str] = SelectionSet()
    selection.add_range(["a", "b"])
    return lambda: selection.items, {
        "add": lambda: selection.add("c"),
        "remove": lambda: selection.remove("a"),
        "toggle": lambda: selection.toggle("a"),
        "add_range": lambda: selection.add_range(["c"]),
        "replace": lambda: selection.replace(["c"]),
        "retain": lambda: selection.retain(lambda key: key == "a"),
        "clear": selection.clear,
        "dispose": selection.dispose,
    }


def _change_set() -> Case:
    changes: ChangeSet[str] = ChangeSet()
    changes.mark_added("a")
    return lambda: (changes.count, changes.is_empty), {
        "mark_added": lambda: changes.mark_added("b"),
        "mark_changed": lambda: changes.mark_changed("b"),
        "mark_removed": lambda: changes.mark_removed("a"),
        "take": changes.take,
        "dispose": changes.dispose,
    }


def _choice_state() -> Case:
    choice = ChoiceState("ab")
    return lambda: (choice.current, choice.options), {
        "select": lambda: choice.select("b"),
        "dispose": choice.dispose,
    }


def _view_operations(
    view: FilteredCompositeVM[Any], calls: list[int]
) -> tuple[Callable[[], Any], dict[str, Callable[[], object]]]:
    notified: list[None] = []
    view.on_changed.subscribe(notified.append)
    current = view.visible[1]
    view.set_current(current)
    return lambda: (view_state(view), len(calls), len(notified)), {
        "set_predicate": lambda: view.set_predicate(lambda _row: False),
        "set_key": lambda: view.set_key(lambda row: row.name, reverse=True),
        "refresh": view.refresh,
        "set_current": lambda: view.set_current(None),
        "current": lambda: setattr(view, "current", None),
        "move_to_next_visible": view.move_to_next_visible,
        "move_to_previous_visible": view.move_to_previous_visible,
        "move_to_first_visible": view.move_to_first_visible,
        "move_to_last_visible": view.move_to_last_visible,
        "dispose": view.dispose,
    }


def _filtered_composite_vm() -> Case:
    calls: list[int] = []

    def visible(_row: object) -> bool:
        calls.append(1)
        return True

    return _view_operations(
        FilteredCompositeVM(make_rows("a", "b", "c")[0], predicate=visible), calls
    )


def _scored_filtered_composite_vm() -> Case:
    calls: list[int] = []

    def score(_row: object) -> int:
        calls.append(1)
        return 1

    view = ScoredFilteredCompositeVM(make_rows("a", "b", "c")[0], scorer=score)
    read, operations = _view_operations(view, calls)
    return read, {**operations, "refresh_scores": view.refresh_scores}


def _tree_selection() -> Case:
    root, child, selection = make_tree()
    selection.select(child)
    return lambda: selection.current, {
        "select": lambda: selection.select(root),
        "clear": selection.clear,
        "dispose": selection.dispose,
    }


def _notification_vm() -> Case:
    hub, scheduler, notification = make_notification()
    vm = NotificationVM(notification, hub, scheduler)
    pending: list[int] = []
    hub.pending.subscribe(lambda notifications: pending.append(len(notifications)))
    return lambda: (vm.is_resolved, list(pending)), {
        "notify_external_resolve": vm.notify_external_resolve,
        "dismiss_command": vm.dismiss_command.execute,
        "dispose": vm.dispose,
    }


def _confirmation_vm() -> Case:
    hub, scheduler, notification = make_notification()
    vm = ConfirmationVM(notification, hub, scheduler)
    return lambda: vm.is_resolved, {
        "approve_command": vm.approve_command.execute,
        "reject_command": vm.reject_command.execute,
    }


def _modal_vm() -> Case:
    modal: ModalVM[str] = ModalVM("cancelled")
    return lambda: (modal.is_dismissed, modal.result), {
        "dismiss": lambda: modal.dismiss("ok"),
        "dispose": modal.dispose,
    }


CASES = [
    _expandable_state,
    _discriminator_vm,
    _form_vm,
    _derived_property,
    _searchable_state,
    _paged_composition,
    _token_paged_composition,
    _serviced_observable_collection,
    _keyed_serviced_observable_collection,
    _observable_list,
    _observable_dictionary,
    _selection_set,
    _change_set,
    _choice_state,
    _filtered_composite_vm,
    _scored_filtered_composite_vm,
    _tree_selection,
    _notification_vm,
    _confirmation_vm,
    _modal_vm,
]


@pytest.mark.parametrize("build", CASES, ids=lambda build: build.__name__.strip("_"))
async def test_each_operation_refuses_inside_an_evaluation(build: Callable[[], Case]) -> None:
    """R5.7, R16.7: the operation raises exactly ReactiveWriteError and changes nothing."""
    refuses(*build())


@pytest.mark.parametrize("build", CASES, ids=lambda build: build.__name__.strip("_"))
async def test_each_operation_runs_untracked_in_another_frame(build: Callable[[], Case]) -> None:
    """R5.7: an operation that a frame may run adds nothing to its dependencies."""
    _read, operations = build()
    for name in operations:
        if name == "batch_update" or name.endswith("approve_async"):
            continue
        frame = RecordingFrame()
        _read, fresh = build()
        run_frame(frame, fresh[name], evaluation=False)
        assert frame.sources == [], name


def _serviced() -> ServicedObservableCollection[int]:
    return ServicedObservableCollection()


def _keyed() -> KeyedServicedObservableCollection[int, int]:
    return KeyedServicedObservableCollection(lambda item: item)


@pytest.mark.parametrize("make", [_serviced, _keyed])
def test_an_effect_that_pops_runs_once_and_removes_one_item(
    make: Callable[[], MutableSequence[int]],
) -> None:
    """R5.7, R9.2: the read inside ``pop()`` is no dependency of the effect."""
    items = make()
    items.extend([1, 2, 3, 4])
    popped: list[int] = []

    StubEffect(GraphVM("vm").owner, lambda: popped.append(items.pop())).start()

    assert popped == [4]
    assert list(items) == [1, 2, 3]


@pytest.mark.parametrize("operation", ["extend", "__iadd__"])
@pytest.mark.parametrize("make", [_serviced, _keyed])
def test_an_effect_that_extends_does_not_follow_the_other_collection(
    make: Callable[[], MutableSequence[int]], operation: str
) -> None:
    """R5.7: ``a.extend(b)`` and ``a += b`` record no read of *b*."""
    a, b = make(), make()
    b.append(1)
    runs: list[None] = []

    def body() -> None:
        runs.append(None)
        getattr(a, operation)(b)

    StubEffect(GraphVM("vm").owner, body).start()
    b.append(2)

    assert len(runs) == 1
    assert list(a) == [1]


@pytest.mark.parametrize("make", [_serviced, _keyed])
def test_a_pop_of_an_empty_collection_is_refused_inside_an_evaluation(
    make: Callable[[], MutableSequence[int]],
) -> None:
    """R5.7: the refusal comes before the index check."""
    refuses(lambda: None, {"pop": make().pop})


def test_an_operation_records_nothing_of_what_the_keys_read() -> None:
    """R5.7: the ``==`` and ``hash`` of a key are user code of the operation."""
    expansion = ExpandableState()

    class Key:
        def __hash__(self) -> int:
            return hash(expansion.is_expanded)

        def __eq__(self, other: object) -> bool:
            return expansion.is_expanded is False

    selection: SelectionSet[Key] = SelectionSet()
    keyed: KeyedServicedObservableCollection[Key, Key] = KeyedServicedObservableCollection(
        lambda item: item
    )
    operations: list[Callable[[Key], object]] = [
        selection.add,
        selection.toggle,
        selection.add,
        selection.remove,
        keyed.append,
        keyed.remove,
        keyed.append,
        keyed.delete,
    ]
    for operation in operations:
        frame = RecordingFrame()
        run_frame(frame, partial(operation, Key()), evaluation=False)
        assert frame.sources == []
    assert selection.count == len(keyed) == 0


def test_a_frame_that_builds_an_object_does_not_depend_on_what_its_callbacks_read() -> None:
    """R5.7: the first projection or validation is the object's own work."""
    source, _ = make_rows("a")
    items: ObservableList[str] = ObservableList()
    builds: list[Callable[[], object]] = [
        lambda: FilteredCompositeVM(source),
        lambda: SearchableState(lambda: items, lambda item, term: term in item),
        lambda: FormVM(1, saved, model_validator=lambda _model: {"items": str(items.count)}),
    ]
    for build in builds:
        frame = RecordingFrame()
        run_frame(frame, build, evaluation=False)
        assert frame.sources == []


def test_a_raise_runs_its_listeners_untracked() -> None:
    """R5.8: also the last raise of a disposed command."""
    expansion = ExpandableState()
    command = AsyncRelayCommand.builder().task(lambda: asyncio.sleep(0)).build()
    heard: list[bool] = []
    command.can_execute_changed.subscribe(lambda _value: heard.append(expansion.is_expanded))
    for act in (command.raise_can_execute_changed, command.dispose):
        frame = RecordingFrame()
        run_frame(frame, act, evaluation=False)
        assert frame.sources == []
    assert heard == [False, False]


def test_fix_r1_a_mutation_inside_a_computed_raises_before_it_changes_anything() -> None:
    """R5.7, R16.7 (``fix-r1``): also for an object that no frame read before."""
    expansion = ExpandableState()

    def meddle() -> bool:
        expansion.expand()
        return True

    computed = probe(MessageHub(), meddle)
    with pytest.raises(ReactiveWriteError) as raised:
        _ = computed.value
    assert type(raised.value) is ReactiveWriteError
    assert expansion.is_expanded is False


def test_a_refused_operation_keeps_the_overridden_method_of_a_subclass() -> None:
    """R5.7: a subclass override runs, and the base mutation that it calls is refused."""
    calls: list[str] = []

    class Logged(ObservableList[int]):
        def append(self, item: int) -> None:
            calls.append("append")
            super().append(item)

    items = Logged()
    refuses(lambda: list(items), {"add": lambda: items.add(1)})
    assert calls
    items.add(2)
    assert list(items) == [2]


# ── Command executions ───────────────────────────────────────────────────────


async def _confirmed() -> bool:
    return True


def _commands(ran: list[str]) -> dict[str, Callable[[], object]]:
    relay = RelayCommand.builder().task(lambda: ran.append("relay")).build()

    async def work() -> None:
        ran.append("async")

    return {
        "RelayCommand": relay.execute,
        "RelayCommandOf": partial(
            RelayCommandOf[int].builder().task(lambda _value: ran.append("of")).build().execute,
            1,
        ),
        "AsyncRelayCommand": AsyncRelayCommand.builder().task(work).build().execute,
        "CompositeCommand": CompositeCommand(relay).execute,
        "DecoratorCommand": DecoratorCommand(
            relay, pre_execute=lambda: ran.append("pre"), post_execute=lambda: ran.append("post")
        ).execute,
        "ConfirmationDecoratorCommand": ConfirmationDecoratorCommand(relay, _confirmed).execute,
    }


@pytest.mark.parametrize("name", list(_commands([])))
async def test_command_execute_refuses_inside_an_evaluation(name: str) -> None:
    """R5.7: execute() raises and runs neither the task nor an action of a decorator."""
    ran: list[str] = []
    refuses(lambda: list(ran), {"execute": _commands(ran)[name]})
    for _ in range(5):
        await asyncio.sleep(0)
    assert ran == []


@pytest.mark.parametrize("name", list(_commands([])))
async def test_command_execute_runs_untracked_in_another_frame(name: str) -> None:
    """R5.7: the reads of a predicate and of a task are no dependency of the caller's frame."""
    expansion = ExpandableState(True)
    frame = RecordingFrame()
    ran: list[bool] = []

    async def work() -> None:
        ran.append(expansion.is_expanded)

    def task(_value: object = None) -> None:
        ran.append(expansion.is_expanded)

    def allowed(_value: object = None) -> bool:
        return expansion.is_expanded

    relay = RelayCommand.builder().task(task).predicate(allowed).build()
    execute: dict[str, Callable[[], object]] = {
        "RelayCommand": relay.execute,
        "RelayCommandOf": partial(
            RelayCommandOf[int].builder().task(task).predicate(allowed).build().execute, 1
        ),
        "AsyncRelayCommand": AsyncRelayCommand.builder()
        .task(work)
        .predicate(allowed)
        .build()
        .execute,
        "CompositeCommand": CompositeCommand(relay).execute,
        "DecoratorCommand": DecoratorCommand(relay, extra_predicate=allowed).execute,
        "ConfirmationDecoratorCommand": ConfirmationDecoratorCommand(relay, _confirmed).execute,
    }
    run_frame(frame, execute[name], evaluation=False)
    for _ in range(5):
        await asyncio.sleep(0)
    assert ran == [True]
    assert frame.sources == []


def test_command_execute_is_no_library_write() -> None:
    """R15.2: each write of the task is announced as it happens."""
    hub = MessageHub()
    mirror = Mirror(hub)
    log = messages(hub)

    def task() -> None:
        mirror.set(copy=1)
        log.append("between")
        mirror.set(copy=2)

    RelayCommand.builder().task(task).build().execute()
    assert log == ["mirror.copy", "between", "mirror.copy"]


async def test_async_relay_command_cancel_refuses_inside_an_evaluation() -> None:
    """R5.7: cancel() leaves the run in flight."""
    gate = asyncio.Event()
    finished: list[bool] = []

    async def work() -> None:
        await gate.wait()
        finished.append(True)

    command = AsyncRelayCommand.builder().task(work).build()
    running = asyncio.ensure_future(command.execute_async())
    await asyncio.sleep(0)
    refuses(lambda: command.is_executing, {"cancel": command.cancel})
    gate.set()
    await running
    assert finished == [True]


async def test_async_relay_command_dispose_in_an_evaluation_still_cancels_the_run() -> None:
    """The teardown cancels a disposed command, and its override of cancel() still runs."""
    cancelled: list[str] = []

    class Logged(AsyncRelayCommand):
        def cancel(self) -> None:
            cancelled.append("cancel")
            super().cancel()

    async def work() -> None:
        await asyncio.Event().wait()

    command = Logged(work, None, [])
    running = asyncio.ensure_future(command.execute_async())
    await asyncio.sleep(0)
    computed = probe(MessageHub(), command.dispose)
    assert computed.value is None
    await asyncio.wait_for(running, 1)
    assert cancelled == ["cancel"]
    assert command.is_executing is False


async def test_execute_async_makes_only_a_coroutine_inside_an_evaluation() -> None:
    """R5.7: the coroutine functions refuse nothing at the call, and change nothing (#2129)."""
    ran: list[str] = []

    async def work() -> None:
        ran.append("async")

    command = AsyncRelayCommand.builder().task(work).build()
    for target in (command, ConfirmationDecoratorCommand(command, _confirmed)):
        ran.clear()
        coroutine = probe(MessageHub(), target.execute_async).value
        assert ran == []
        assert not command.is_executing
        await coroutine
        assert ran == ["async"]
