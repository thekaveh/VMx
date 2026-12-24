"""Producer order, storage and disposal of the native nodes of library objects, phase 3b.

R9.8 (a form or a collection flushes what it queued before its hub message),
R15.1 (nodes are made on demand and dropped at disposal), R17.2 (a frame keeps
no disposed source reachable) and the switch of §7.1.
"""

from __future__ import annotations

import gc
import weakref
from collections.abc import Callable
from functools import partial
from typing import Any

import pytest

from tests.unit.reactive.library_support import (
    library_objects,
    make_tree,
    saved,
)
from tests.unit.reactive.native_support import Trigger, messages, on_trigger, probe
from tests.unit.reactive.support import RecordingFrame
from tests.unit.reactive.vm_support import services
from vmx._reactive import graph, native
from vmx._reactive.graph import QueueEntry, run_frame
from vmx.capabilities.choice_state import ChoiceState
from vmx.capabilities.expandable_state import ExpandableState
from vmx.collections.change_set import ChangeSet
from vmx.collections.keyed_serviced_observable_collection import KeyedServicedObservableCollection
from vmx.collections.observable_dictionary import ObservableDictionary
from vmx.collections.observable_list import ObservableList
from vmx.collections.selection_set import SelectionSet
from vmx.collections.serviced_observable_collection import ServicedObservableCollection
from vmx.components.component_vm import ComponentVMOf
from vmx.forms.form_vm import FormVM
from vmx.services.message_hub import MessageHub
from vmx.state.discriminator_vm import DiscriminatorVM

Step = Callable[[], object]


# ── Producer order (R9.8) ────────────────────────────────────────────────────


class _Producer:
    """The announcement queue sees an object of this kind as an owner of entries."""

    label = "producer"
    disposing = False
    development_diagnostics = True


class _ServicedProducer(_Producer, ServicedObservableCollection[int]):
    pass


class _KeyedProducer(_Producer, KeyedServicedObservableCollection[int, int]):
    pass


class _DictionaryProducer(_Producer, ObservableDictionary[int, int, int]):
    pass


class _FormProducer(_Producer, FormVM[int]):
    pass


def _form_producer(hub: MessageHub[Any]) -> tuple[Any, list[Step]]:
    form = _FormProducer(1, saved, hub)
    return form, [lambda: form.set_model(2), form.deny_command.execute, lambda: form.reset(4)]


def _serviced_producer(hub: MessageHub[Any]) -> tuple[Any, list[Step]]:
    items = _ServicedProducer(hub)
    return items, [lambda: items.append(1), items.clear]


def _keyed_producer(hub: MessageHub[Any]) -> tuple[Any, list[Step]]:
    items = _KeyedProducer(lambda item: item, hub)
    return items, [lambda: items.append(1), items.clear]


def _dictionary_producer(hub: MessageHub[Any]) -> tuple[Any, list[Step]]:
    entries = _DictionaryProducer(hub)
    return entries, [
        lambda: entries.add(1, 1, 1),
        lambda: entries.__setitem__((1, 1), 2),
        lambda: entries.remove(1, 1),
        lambda: entries.add(1, 1, 1),
        entries.clear,
    ]


@pytest.mark.usefixtures("native_tracking")
@pytest.mark.parametrize(
    "build", [_form_producer, _serviced_producer, _keyed_producer, _dictionary_producer]
)
def test_each_form_and_collection_send_flushes_its_producer_first(
    build: Callable[[MessageHub[Any]], tuple[Any, list[Step]]],
) -> None:
    """R9.8: what the sender queued before reaches the hub's observers before its message.

    No library object queues an entry of its own today, so the test queues one.
    """
    hub: MessageHub[Any] = MessageHub()
    sender, steps = build(hub)
    trigger = Trigger(hub)
    log: list[str] = []
    hub.messages.subscribe(
        lambda message: log.append("sent") if message.sender_object is sender else None
    )

    def act() -> None:
        # Inside the drain of the trigger, so the entry stays queued until the flush.
        graph.enqueue(
            QueueEntry("announce", sender, "producer.x", object(), lambda: log.append("queued"))
        )
        step()

    on_trigger(hub, trigger, act)
    for number, step in enumerate(steps):  # noqa: B007 - read by act()
        log.clear()
        trigger.set(go=not trigger.go)
        assert log[:2] == ["queued", "sent"], number


# ── Storage, disposal and retention (R15.1, R17.2) ───────────────────────────


@pytest.mark.usefixtures("native_tracking")
@pytest.mark.parametrize("name", list(library_objects()))
def test_a_disposed_object_drops_its_nodes_and_records_nothing(name: str) -> None:
    """R15.1, R5.6: storage is lazy, and a read after dispose() records nothing."""
    target, read = library_objects()[name]
    assert "_native_nodes" not in vars(target)
    read(target)
    assert "_native_nodes" not in vars(target)
    frame = RecordingFrame()
    run_frame(frame, lambda: read(target), evaluation=True)
    own = [node for node in frame.sources if node in target._native_nodes.values()]
    assert own
    target.dispose()
    assert target._native_nodes == {}
    after = RecordingFrame()
    run_frame(after, lambda: read(target), evaluation=True)
    assert not set(own) & set(after.sources)
    assert target._native_nodes == {}


@pytest.mark.usefixtures("native_tracking")
@pytest.mark.parametrize("name", list(library_objects()))
def test_a_disposed_object_gc(name: str) -> None:
    """R17.2: a frame that read a disposed object does not keep it reachable."""
    target, read = library_objects()[name]
    frame = RecordingFrame()
    run_frame(frame, partial(read, target), evaluation=True)
    assert frame.sources
    target.dispose()
    probe_ref = weakref.ref(target)
    del target
    gc.collect()
    assert probe_ref() is None


@pytest.mark.usefixtures("native_tracking")
def test_a_dropped_serviced_collection_gc() -> None:
    """R17.2: a serviced collection has no dispose(); its nodes go with it."""
    items: ServicedObservableCollection[int] = ServicedObservableCollection()
    frame = RecordingFrame()
    run_frame(frame, partial(len, items), evaluation=True)
    assert frame.sources
    ref = weakref.ref(items)
    del items
    gc.collect()
    assert ref() is None


@pytest.mark.usefixtures("native_tracking")
def test_a_disposed_view_model_gc() -> None:
    """R17.2: a native node refers to its view-model weakly, so a frame keeps none alive."""
    vm = ComponentVMOf[int](name="vm", model=1, **services())
    frame = RecordingFrame()
    run_frame(frame, partial(getattr, vm, "model"), evaluation=True)
    assert [node.name for node in frame.sources] == ["model"]
    vm.dispose()
    owner = frame.sources[0].owner
    assert owner is not None and owner.label == "ComponentVMOf(vm)"
    ref = weakref.ref(vm)
    del vm
    gc.collect()
    assert ref() is None
    assert owner.disposing
    assert owner.label == "a collected view-model"


@pytest.mark.usefixtures("native_tracking")
def test_disposal_announces_what_it_changes() -> None:
    """R15.1: a disposal that empties or resets a value commits it before it drops the nodes."""
    _root, child, tree = make_tree()
    tree.select(child)
    state = DiscriminatorVM("a")
    state.modal_open("m")
    selection: SelectionSet[int] = SelectionSet()
    selection.add(1)
    changes: ChangeSet[int] = ChangeSet()
    changes.mark_added(1)
    choice = ChoiceState("ab")
    cases: list[tuple[Any, Callable[[], Any]]] = [
        (state, lambda: state.modal_depth),
        (selection, lambda: selection.count),
        (changes, lambda: changes.count),
        (choice, lambda: choice.options),
        (tree, lambda: tree.current),
    ]
    for target, read in cases:
        hub = MessageHub()
        reader = probe(hub, read)
        log = messages(hub, "probe")
        target.dispose()
        assert log == ["probe.value"], target
        assert reader.value == read(), target


# ── The switch ───────────────────────────────────────────────────────────────


@pytest.mark.usefixtures("native_tracking_off")
def test_with_the_switch_off_no_library_object_makes_a_node() -> None:
    """§7.1: no native dependency, no refusal and no new attribute."""
    assert not native.active
    for name, (target, read) in library_objects().items():
        before = set(vars(target))
        frame = RecordingFrame()
        run_frame(frame, lambda read=read, target=target: read(target), evaluation=True)  # type: ignore[misc]
        assert frame.sources == [], name
        target.dispose()
        assert set(vars(target)) == before, name


@pytest.mark.usefixtures("native_tracking_off")
def test_with_the_switch_off_a_mutation_inside_an_evaluation_is_not_refused() -> None:
    """§7.1: the operations behave as before."""
    items: ObservableList[int] = ObservableList()
    expansion = ExpandableState()

    def change_both() -> int:
        items.append(1)
        expansion.expand()
        return items.count

    assert probe(MessageHub(), change_both).value == 1
    assert expansion.is_expanded
