"""``read(source, name)`` and announcement nodes (R15.3, R15.4), phase 3b.

A computed follows a view-model that notifies by hand through an announcement
node, and once the view-model registers the name, the same call reads the node.
A forwarding decorator is a source of its own. Announcement nodes need no switch,
so the ``either_switch`` tests run with native tracking on and off. The cases
named ``fix_r1`` and ``fix_r2`` port the prototype tests of those files.
"""

from __future__ import annotations

import asyncio
import gc
import logging
import weakref
from collections.abc import Callable, Iterator
from functools import partial
from typing import Any, cast

import pytest

from tests.unit.reactive.library_support import library_objects
from tests.unit.reactive.native_support import Legacy, Mirror, messages, probe
from tests.unit.reactive.support import RecordingFrame
from tests.unit.reactive.vm_support import services
from vmx._reactive import native
from vmx._reactive.activation import activate
from vmx._reactive.errors import ReactiveWriteError
from vmx._reactive.graph import run_frame
from vmx._reactive.read import _native_rows, read
from vmx._reactive.registration import StateWriter
from vmx.capabilities.expandable_state import ExpandableState
from vmx.collections.keyed_serviced_observable_collection import KeyedServicedObservableCollection
from vmx.collections.observable_dictionary import ObservableDictionary
from vmx.collections.observable_list import ObservableList, ReadOnlyObservableList
from vmx.collections.serviced_observable_collection import ServicedObservableCollection
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.components.readonly_component_vm import ReadonlyComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.forwarding.component import ForwardingComponentVM
from vmx.hierarchical.hierarchical_vm import HierarchicalVM
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub
from vmx.state.async_resource_vm import AsyncResourceVM


@pytest.fixture(params=["on", "off"])
def either_switch(request: pytest.FixtureRequest) -> Iterator[None]:
    """Run the test with native tracking on, then off."""
    saved = native.active
    native._set_native_tracking(request.param == "on")
    try:
        yield
    finally:
        native._set_native_tracking(saved)


class Decorator(ForwardingComponentVM[Any]):
    """A forwarding decorator that passes ``count`` on, and sends names by hand."""

    def __init__(self, wrapped: Any) -> None:
        super().__init__(wrapped)

    @property
    def count(self) -> Any:
        return cast(Any, self._wrapped).count

    def ping(self, name: str) -> None:
        self._notify_property_changed(name)

    def ping_locally(self, name: str) -> None:
        self._raise_property_changed(name)


def sources(frame: RecordingFrame) -> list[tuple[str, str]]:
    return [(node.kind, node.name) for node in frame.sources]


# ── read() of a view-model (prototype ``interop.test.ts``) ───────────────────


@pytest.mark.usefixtures("either_switch")
def test_read_follows_a_view_model_that_notifies_by_hand() -> None:
    """R15.3: the helper bumps the announcement node."""
    hub = MessageHub()
    legacy = Legacy(hub)
    reactive = probe(hub, lambda: read(legacy, "count") * 2, "reactive")
    log = messages(hub)
    legacy.bump()
    assert log == ["legacy.count", "reactive.value"]
    assert reactive.value == 2


@pytest.mark.usefixtures("either_switch")
def test_read_follows_the_registered_node() -> None:
    """R15.4: a registered name is read through its node, which is announced first."""
    hub = MessageHub()
    migrated = Mirror(hub, "migrated")
    reactive = probe(hub, lambda: read(migrated, "copy") * 2, "reactive")
    frame = RecordingFrame()
    run_frame(frame, lambda: read(migrated, "copy"), evaluation=True)
    assert sources(frame) == [("state", "copy")]
    log = messages(hub)
    migrated.set(copy=4)
    assert log == ["migrated.copy", "reactive.value"]
    assert reactive.value == 8


@pytest.mark.usefixtures("native_tracking")
async def test_read_follows_library_objects_and_rejects_plain_ones() -> None:
    """R15.3, §4.7: a native property is tracked; a plain object is a usage error."""
    hub = MessageHub()
    expansion = ExpandableState()
    command = AsyncRelayCommand.builder().task(lambda: asyncio.sleep(0)).build()
    probe(hub, lambda: read(expansion, "is_expanded"), "open")
    probe(hub, lambda: read(command, "is_executing"), "busy")
    log = messages(hub)
    expansion.expand()
    running = asyncio.ensure_future(command.execute_async())
    await asyncio.sleep(0)
    assert log == ["open.value", "busy.value"]
    await running
    assert log == ["open.value", "busy.value", "busy.value"]


class Plain:
    topic = "t1"


@pytest.mark.usefixtures("either_switch")
def test_read_rejects_what_has_no_node() -> None:
    """§4.7: exactly RuntimeError, inside and outside a frame."""
    entries: ObservableDictionary[str, int, str] = ObservableDictionary()
    rejected: list[tuple[object, str]] = [
        (object(), "x"),
        (Plain(), "topic"),
        (None, "real"),
        (ServicedObservableCollection[int](), "count"),
        (KeyedServicedObservableCollection[int, int](lambda item: item), "count"),
        (entries, "keys1"),
        (ObservableList[int](), "on_reset"),
        (ExpandableState(), "expand_command"),
        (Decorator(Plain()), "topic"),
        (Decorator(Plain()), "status"),
        (ComponentVM, "status"),
    ]
    for source, name in rejected:
        call = partial(read, source, name)
        for attempt in (call, partial(run_frame, RecordingFrame(), call, evaluation=True)):
            with pytest.raises(RuntimeError, match=r"read\(\)") as raised:
                attempt()
            assert type(raised.value) is RuntimeError, (source, name)


@pytest.mark.usefixtures("either_switch")
def test_read_outside_a_frame_records_nothing_and_makes_no_node() -> None:
    """R15.3: only a frame takes the dependency."""
    legacy = Legacy(MessageHub())
    assert read(legacy, "count") == 0
    assert read(ExpandableState(True), "is_expanded") is True
    assert legacy._reactive_state is None


@pytest.mark.usefixtures("either_switch")
def test_read_activates_nothing() -> None:
    """R15.3: the node does not subscribe to ``property_changed`` (trigger b)."""
    legacy = Legacy(MessageHub())
    run_frame(RecordingFrame(), lambda: read(legacy, "count"), evaluation=True)
    assert not legacy._reactive_activated


@pytest.mark.usefixtures("either_switch")
def test_read_follows_a_getter_that_raises() -> None:
    """R16.1: the dependency is recorded before the read."""

    class Late(Legacy):
        ready = False

        @property
        def total(self) -> int:
            if not self.ready:
                raise ValueError("not ready")
            return 7

    hub = MessageHub()
    late = Late(hub)
    reactive = probe(hub, lambda: read(late, "total"))
    with pytest.raises(ValueError, match="not ready"):
        _ = reactive.value
    late.ready = True
    late._notify_property_changed("total")
    assert reactive.value == 7


# ── The bump point (R15.2, R15.3) ────────────────────────────────────────────


@pytest.mark.usefixtures("native_tracking")
def test_fix_r1_read_follows_the_count_of_a_container() -> None:
    """R15.1 (``fix-r1``): ``read(container, "count")`` follows a membership change."""
    hub = MessageHub()
    container: CompositeVM[ComponentVM] = CompositeVM(name="list", **services(hub))
    summary = probe(hub, lambda: f"{read(container, 'count')} rows", "summary")
    log = messages(hub, "summary")
    container.add(ComponentVM(name="row", **services(hub)))
    assert log == ["summary.value"]
    assert summary.value == "1 rows"


@pytest.mark.usefixtures("either_switch")
def test_fix_r2_hub_observer_reads_fresh() -> None:
    """R15.2 (``fix-r2``): the node is bumped before the hub send."""
    hub = MessageHub()
    legacy = Legacy(hub)
    reactive = probe(hub, lambda: read(legacy, "count") * 2)
    seen: list[int] = []

    def observe(message: object) -> None:
        if isinstance(message, PropertyChangedMessage) and message.sender is legacy:
            seen.append(reactive.value)

    hub.messages.subscribe(observe)
    legacy.bump()
    legacy.bump()
    assert seen == [2, 4]


@pytest.mark.usefixtures("native_tracking")
def test_fix_r2_an_expansion_change_commits_before_its_stream_delivers() -> None:
    """R15.2 (``fix-r2``): the native node behind ``read()`` commits first."""
    expansion = ExpandableState()
    item = probe(MessageHub(), lambda: read(expansion, "is_expanded"))
    seen: list[bool] = []
    expansion.is_expanded_changed.subscribe(lambda _value: seen.append(item.value))
    expansion.expand()
    expansion.collapse()
    assert seen == [True, False]


@pytest.mark.usefixtures("either_switch")
def test_fix_r2_a_local_raise_bumps_before_it_delivers() -> None:
    """R15.3: every emission on the VM-local surface bumps, the local-only raise included."""
    hub = MessageHub()
    legacy = Legacy(hub)
    reactive = probe(hub, lambda: read(legacy, "count"))
    seen: list[int] = []
    legacy._property_changed_subject.subscribe(lambda _name: seen.append(reactive.value))
    log = messages(hub)
    legacy.count = 5
    legacy.raise_local("count")
    assert seen == [5]
    assert log == ["probe.value"]
    legacy.raise_local("other")
    assert log == ["probe.value"]


@pytest.mark.usefixtures("either_switch")
def test_a_write_by_an_observer_of_a_followed_send_is_announced_after_it() -> None:
    """R15.2: a followed send is a publication, so it holds the drain."""
    hub = MessageHub()
    legacy = Legacy(hub)
    mirror = Mirror(hub)
    probe(hub, lambda: read(legacy, "count"))
    log: list[str] = []

    def observe(message: object) -> None:
        if isinstance(message, PropertyChangedMessage) and message.sender is legacy:
            mirror.set(copy=legacy.count)

    hub.messages.subscribe(observe)
    mirror._property_changed_subject.subscribe(log.append)
    legacy._property_changed_subject.subscribe(log.append)
    legacy.bump()
    assert log == ["count", "copy"]


@pytest.mark.usefixtures("either_switch")
def test_a_followed_send_inside_an_evaluation_delivers_and_is_reported(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.7: a getter that notifies commits nothing; the error is stream-fed."""
    hub = MessageHub()
    legacy = Legacy(hub)
    reactive = probe(hub, lambda: read(legacy, "count"))
    evaluations = reactive.evaluations
    log = messages(hub, "legacy")
    with caplog.at_level(logging.ERROR, logger="vmx._reactive.graph"):
        probe(hub, legacy.bump, "bumper")
    assert log == ["legacy.count"]
    assert reactive.evaluations == evaluations
    assert [
        type(record.exc_info[1]) for record in caplog.records if record.exc_info is not None
    ] == [ReactiveWriteError]


# ── A name that is registered later (R15.4, proposal §6 question 1) ──────────


@pytest.mark.usefixtures("either_switch")
def test_read_before_a_registration_follows_the_registered_node_after_it() -> None:
    """R15.3: the graph's own announcement bumps the announcement node, once."""

    class Migrating(ComponentVM):
        def __init__(self, hub: MessageHub) -> None:
            super().__init__(name="n", **services(hub))

        def migrate(self) -> StateWriter:
            del self.__dict__["count"]
            return self._observable(count=1)

    hub = MessageHub()
    n = Migrating(hub)
    n.__dict__["count"] = 1
    reactive = probe(hub, lambda: read(n, "count") * 2, "reactive")
    write = n.migrate()
    log = messages(hub)
    write(count=5)
    assert log == ["n.count", "reactive.value"]
    assert reactive.value == 10
    evaluations = reactive.evaluations
    write(count=6)
    assert reactive.value == 12
    assert reactive.evaluations == evaluations + 1


@pytest.mark.usefixtures("either_switch")
def test_read_before_a_computed_is_registered_follows_it_after_its_activation() -> None:
    """R15.3: the first announcement of the computed bumps the node."""

    class Late(Legacy):
        def __init__(self, hub: MessageHub) -> None:
            super().__init__(hub, "late")
            self.set: StateWriter = self._observable(base=1)

        @property
        def total(self) -> int:
            return cast(int, cast(Any, self).base) * 10

    hub = MessageHub()
    late = Late(hub)
    reactive = probe(hub, lambda: read(late, "total"))
    assert reactive.value == 10
    late._computed("total")
    activate(late)
    late.set(base=2)
    assert reactive.value == 20


# ── Forwarding decorators ────────────────────────────────────────────────────


@pytest.mark.usefixtures("either_switch")
def test_read_through_a_decorator_follows_the_wrapped_view_model() -> None:
    """R15.3, ADR-0233: also through two layers."""
    hub = MessageHub()
    legacy = Legacy(hub)
    inner = Decorator(legacy)
    for source in (inner, Decorator(inner)):
        reactive = probe(hub, lambda source=source: read(source, "count"))  # type: ignore[misc]
        legacy.bump()
        assert reactive.value == legacy.count


@pytest.mark.usefixtures("either_switch")
def test_read_through_a_decorator_follows_what_that_decorator_sends() -> None:
    """R15.3: a decorator is a source of its own, for both kinds of send."""

    class Priced(Decorator):
        price = 1

    hub = MessageHub()
    legacy = Legacy(hub)
    inner = Priced(legacy)
    outer = Decorator(inner)
    other = Priced(legacy)
    reactive = probe(hub, lambda: read(inner, "price"))
    log = messages(hub, "probe")
    for send in (inner.ping, inner.ping_locally):
        log.clear()
        inner.price += 1
        send("price")
        assert log == ["probe.value"]
        assert reactive.value == inner.price
    evaluations = reactive.evaluations
    for unrelated in (other.ping, other.ping_locally, outer.ping):
        unrelated("price")
    inner.ping("other")
    assert reactive.evaluations == evaluations


@pytest.mark.usefixtures("either_switch")
def test_a_send_of_a_decorator_bumps_no_node_of_the_wrapped_view_model() -> None:
    """R15.3: the property of the view-model did not change."""
    hub = MessageHub()
    legacy = Legacy(hub)
    decorator = Decorator(legacy)
    reactive = probe(hub, lambda: read(legacy, "count"))
    evaluations = reactive.evaluations
    decorator.ping("count")
    decorator.ping_locally("count")
    assert reactive.evaluations == evaluations
    legacy.bump()
    assert reactive.value == 1


@pytest.mark.usefixtures("either_switch")
def test_a_send_by_an_observer_of_a_decorators_send_is_its_own() -> None:
    """R15.3: the wrapped view-model's own send during the delivery bumps its own node."""
    hub = MessageHub()
    legacy = Legacy(hub)
    decorator = Decorator(legacy)
    reactive = probe(hub, lambda: read(legacy, "count"))
    sent: list[bool] = []

    def observe(message: object) -> None:
        if (
            isinstance(message, PropertyChangedMessage)
            and message.property_name == "count"
            and not sent
        ):
            sent.append(True)
            legacy.bump()

    hub.messages.subscribe(observe)
    decorator.ping("count")
    assert reactive.value == legacy.count == 1


@pytest.mark.usefixtures("native_tracking")
def test_a_decorators_own_send_of_a_native_name_commits_the_wrapped_node() -> None:
    """R15.1: a computed that reads the property on the decorator follows its hand-written send."""

    class Shouting(ForwardingComponentVM[str]):
        suffix = "!"

        @property
        def model(self) -> str:
            return super().model + self.suffix

        @model.setter
        def model(self, value: str) -> None:
            self._wrapped.model = value

        def shout(self) -> None:
            self.suffix += "!"
            self._notify_property_changed("model")

    hub = MessageHub()
    doc = ComponentVMOf[str](name="doc", model="a", **services(hub))
    decorator = Shouting(doc)
    direct = probe(hub, lambda: decorator.model, "direct")
    bridged = probe(hub, lambda: read(decorator, "model"), "bridged")
    decorator.shout()
    assert direct.value == bridged.value == "a!!"
    doc.model = "b"
    assert direct.value == bridged.value == "b!!"


@pytest.mark.usefixtures("native_tracking")
def test_a_decorators_computed_over_the_wrapped_property_of_its_name_does_not_loop() -> None:
    """R15.3: the graph's announcement of a decorator's name commits no wrapped node."""

    class Doubled(ForwardingComponentVM[Any]):
        def __init__(self, wrapped: Any) -> None:
            super().__init__(wrapped)
            self.evaluations = 0
            self._computed("count")

        @property
        def count(self) -> int:
            self.evaluations += 1
            return cast(int, cast(Any, self._wrapped).count) * 2

    class LocalOnly(Doubled):
        def _notify_property_changed(self, property_name: str) -> None:
            self._raise_property_changed(property_name)

    for decorator_type in (Doubled, LocalOnly):
        hub = MessageHub()
        container: CompositeVM[ComponentVM] = CompositeVM(name="list", **services(hub))
        decorator = decorator_type(container)
        activate(container)
        activate(decorator)
        reactive = probe(hub, lambda decorator=decorator: read(decorator, "count"))  # type: ignore[misc]
        evaluations = decorator.evaluations
        container.add(ComponentVM(name="row", **services(hub)))
        assert decorator.count == reactive.value == 2
        assert decorator.evaluations == evaluations + 1


@pytest.mark.usefixtures("either_switch")
def test_a_decorator_that_registers_a_name_later_is_followed_from_the_registration() -> None:
    """§6 question 1: a frame that read the name through the decorator evaluates again."""

    class Late(Decorator):
        offset = 100

        @property
        def total(self) -> int:
            return cast(int, cast(Any, self._wrapped).count) + self.offset

    hub = MessageHub()
    legacy = Legacy(hub)
    decorator = Late(legacy)
    decorator.__dict__["extra"] = 1
    total = probe(hub, lambda: read(decorator, "total"), "total")
    extra = probe(hub, lambda: read(decorator, "extra"), "extra")
    assert (total.value, extra.value) == (100, 1)
    del decorator.__dict__["extra"]
    log = messages(hub)
    writer = decorator._observable(extra=2)
    assert log == ["extra.value"]
    writer(extra=3)
    assert extra.value == 3
    decorator._computed("total")
    decorator.offset = 200
    decorator._invalidate("total")
    assert total.value == 200


@pytest.mark.usefixtures("either_switch")
def test_an_observer_failure_does_not_fail_a_late_registration_on_a_decorator(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R3.13: the name is registered whatever the drain does."""
    hub = MessageHub()
    decorator = Decorator(Legacy(hub))
    decorator.__dict__["extra"] = 1
    reactive = probe(hub, lambda: read(decorator, "extra"))

    def fail(_name: str) -> None:
        raise ValueError("observer")

    reactive._property_changed_subject.subscribe(fail)
    del decorator.__dict__["extra"]
    with caplog.at_level(logging.ERROR, logger="vmx._reactive.graph"):
        writer = decorator._observable(extra=2)
    assert len(caplog.records) == 1
    with pytest.raises(ValueError, match="observer"):
        writer(extra=3)


@pytest.mark.usefixtures("either_switch")
def test_an_automatic_announcement_of_a_decorator_bumps_no_node_of_the_view_model() -> None:
    """R15.3: a frame that follows the view-model itself is not evaluated again."""

    class Counted(Decorator):
        def __init__(self, wrapped: Any) -> None:
            super().__init__(wrapped)
            self.set: StateWriter = self._observable(amount=1)

    hub = MessageHub()
    legacy = Legacy(hub)
    cast(Any, legacy).amount = 7
    reactive = probe(hub, lambda: read(legacy, "amount"))
    decorator = Counted(legacy)
    evaluations = reactive.evaluations
    log = messages(hub)
    decorator.set(amount=2)
    assert log == ["legacy.amount"]
    assert reactive.evaluations == evaluations


@pytest.mark.usefixtures("either_switch")
def test_read_of_a_registered_computed_calls_its_getter_once() -> None:
    """R3.10, R5.6: before the activation, and after the disposal of a computed never evaluated."""

    class Counting(Legacy):
        def __init__(self, hub: MessageHub) -> None:
            super().__init__(hub)
            self.calls = 0
            self._computed("total")

        @property
        def total(self) -> int:
            self.calls += 1
            return self.count

    vm = Counting(MessageHub())
    for _ in range(2):
        vm.calls = 0
        run_frame(RecordingFrame(), partial(read, vm, "total"), evaluation=True)
        assert vm.calls == 1
        vm.dispose()


@pytest.mark.usefixtures("either_switch")
def test_read_through_a_decorator_stops_at_the_layer_that_registered_the_name() -> None:
    """R15.3: also when the outer decorator overrides the property without reading it."""

    class Computed(Decorator):
        def __init__(self, wrapped: Any) -> None:
            super().__init__(wrapped)
            self.set: StateWriter = self._observable(base=1)
            self._computed("title")

        @property
        def title(self) -> str:
            return str(cast(Any, self).base)

    class Constant(Decorator):
        """Overrides both names and reads neither."""

        base = "constant"
        answers = 0

        @property
        def title(self) -> int:
            self.answers += 1
            return self.answers

    hub = MessageHub()
    legacy = Legacy(hub)
    for activated in (False, True):
        middle = Computed(legacy)
        if activated:
            activate(middle)
        outer = Constant(middle)
        frame = RecordingFrame()
        run_frame(frame, lambda outer=outer: read(outer, "title"), evaluation=True)  # type: ignore[misc]
        names = sources(frame)
        registered = ("computed", "title") if activated else ("invalidation", "title:invalidate")
        assert names[0] == ("announcement", "title")
        assert registered in names
        assert ("announcement", "title") not in names[1:]
        reactive = probe(hub, lambda outer=outer: read(outer, "title"))  # type: ignore[misc]
        before = reactive.value
        middle.set(base=2)
        assert reactive.value != before
    state = RecordingFrame()
    run_frame(state, partial(read, Constant(Computed(legacy)), "base"), evaluation=True)
    assert sources(state) == [("announcement", "base"), ("state", "base")]


# ── Release and retention (R15.3, R17.2) ─────────────────────────────────────


@pytest.mark.usefixtures("either_switch")
def test_a_disposed_source_is_released_and_records_nothing() -> None:
    """R15.3, R5.6: the nodes go when ``property_changed`` completes."""
    hub = MessageHub()
    legacy = Legacy(hub)
    decorator = Decorator(legacy)
    probe(hub, lambda: (read(legacy, "count"), read(decorator, "count")))
    state = legacy._reactive_state
    assert state is not None and state.announcements is not None
    legacy.dispose()
    assert state.announcements is None
    for source in (legacy, decorator):
        frame = RecordingFrame()
        run_frame(frame, partial(read, source, "count"), evaluation=True)
        assert frame.sources == []
    assert state.announcements is None


@pytest.mark.usefixtures("either_switch")
def test_an_emission_between_disposed_and_the_completion_still_bumps() -> None:
    """R15.3: every emission on the VM-local surface bumps, until the stream completes."""

    class Farewell(Legacy):
        def _on_dispose(self) -> None:
            super()._on_dispose()
            self.count = -1
            self._raise_property_changed("count")

    hub = MessageHub()
    legacy = Farewell(hub)
    reactive = probe(hub, lambda: read(legacy, "count"))
    legacy.dispose()
    assert reactive.value == -1


@pytest.mark.usefixtures("either_switch")
def test_a_disposed_source_gc() -> None:
    """R15.3, R17.2: no frame keeps a disposed source, or a decorator, reachable."""
    hub = MessageHub()
    legacy = Legacy(hub)
    decorator = Decorator(legacy)
    frames = [RecordingFrame(), RecordingFrame()]
    run_frame(frames[0], partial(read, legacy, "count"), evaluation=True)
    run_frame(frames[1], partial(read, decorator, "count"), evaluation=True)
    legacy.dispose()
    refs: list[weakref.ref[Any]] = [weakref.ref(legacy), weakref.ref(decorator)]
    owners = [node.owner for frame in frames for node in frame.sources]
    del legacy, decorator
    gc.collect()
    assert [ref() for ref in refs] == [None, None]
    assert all(owner is not None and owner.label == "a collected view-model" for owner in owners)
    assert not any(owner.development_diagnostics for owner in owners if owner is not None)


@pytest.mark.usefixtures("either_switch")
def test_short_lived_decorators_leave_nothing_on_the_view_model_gc() -> None:
    """R15.3: the nodes of a decorator go with it."""
    legacy = Legacy(MessageHub())
    kept = Decorator(legacy)
    for _ in range(20):
        run_frame(RecordingFrame(), partial(read, Decorator(legacy), "count"), evaluation=True)
    run_frame(RecordingFrame(), partial(read, kept, "count"), evaluation=True)
    gc.collect()
    state = legacy._reactive_state
    assert state is not None and state.announcements is not None
    assert list(state.announcements.decorators) == [id(kept)]


@pytest.mark.usefixtures("either_switch")
def test_an_announcement_node_carries_the_switch_and_the_label_of_its_source() -> None:
    """R19.11, R9.6: the hub of the identity decides."""
    for enabled in (True, False):
        legacy = Legacy(MessageHub(development_diagnostics=enabled))
        for source, label in ((legacy, "Legacy(legacy)"), (Decorator(legacy), "Decorator(legacy)")):
            frame = RecordingFrame()
            run_frame(frame, partial(read, source, "count"), evaluation=True)
            owner = frame.sources[0].owner
            assert owner is not None
            assert owner.label == label
            assert owner.development_diagnostics is enabled


# ── The rows of the native properties (R15.1) ────────────────────────────────


async def _never() -> str:
    raise AssertionError("the loader is never called")


def _sample(cls: type) -> Any:
    """One object of *cls*, or of a concrete class below it."""
    vm = {"name": "vm", **services()}
    if cls.__name__.startswith("AggregateVM"):
        slots = {
            f"component_{slot}": lambda: ComponentVM(name="slot", **services())
            for slot in range(1, int(cls.__name__[-1]) + 1)
        }
        return cls(**vm, **slots)
    samples: dict[str, Callable[[], Any]] = {
        "ComponentVMBase": lambda: ComponentVM(**vm),
        "ComponentVMOf": lambda: ComponentVMOf[int](model=1, **vm),
        "ReadonlyComponentVMOf": lambda: ReadonlyComponentVMOf[int](model=1, **vm),
        "_CompositeVMBase": lambda: CompositeVM[ComponentVM](**vm),
        "AsyncResourceVM": lambda: AsyncResourceVM[str](loader=_never, **vm),
        "HierarchicalVM": lambda: HierarchicalVM[str, Any]("vm", lambda _node: (), **vm),
        "ReadOnlyObservableList": lambda: ReadOnlyObservableList(ObservableList[int]()),
    }
    make = samples.get(cls.__name__)
    return library_objects()[cls.__name__][0] if make is None else make()


def test_each_row_names_a_property_of_its_class() -> None:
    """R15.1: a renamed property fails here."""
    for cls, names in _native_rows().items():
        for name in names:
            assert isinstance(getattr(cls, name), property), (cls, name)


@pytest.mark.usefixtures("native_tracking")
def test_read_records_the_nodes_that_the_getter_of_a_library_object_reads() -> None:
    """R15.3: so an override of the getter is followed as the library's own."""
    for cls, names in _native_rows().items():
        source = _sample(cls)
        if issubclass(cls, ComponentVMBase):
            continue
        for name, nodes in names.items():
            frame = RecordingFrame()
            run_frame(frame, partial(getattr, source, name), evaluation=True)
            own = [node.name for node in frame.sources if node in source._native_nodes.values()]
            assert own == list(nodes), (cls, name)


@pytest.mark.usefixtures("native_tracking")
def test_read_follows_an_override_of_a_library_object_that_reads_no_node() -> None:
    """R15.3: the native nodes are recorded whatever the getter reads."""

    class Doubled(ObservableList[int]):
        @property
        def count(self) -> int:
            return len(self._items) * 2

    class DoubledView(ReadOnlyObservableList[int]):
        @property
        def count(self) -> int:
            return len(self._source._items) * 2

    items = Doubled()
    for source in (items, DoubledView(items)):
        reactive = probe(MessageHub(), partial(read, source, "count"))
        items.append(1)
        assert reactive.value == len(items) * 2


@pytest.mark.usefixtures("native_tracking")
def test_read_follows_a_hand_written_send_of_the_alias_of_a_native_name() -> None:
    """R15.3: ``current_child`` reads the node of ``current``, and a send of it is followed."""

    class Offset(CompositeVM[ComponentVM]):
        offset = 1

        @property
        def current_child(self) -> object | None:
            return self.offset

    container = Offset(name="list", **services())
    reactive = probe(MessageHub(), lambda: read(container, "current_child"))
    container.offset = 2
    container._notify_property_changed("current_child")
    assert reactive.value == 2


@pytest.mark.usefixtures("native_tracking")
@pytest.mark.parametrize("cls", list(_native_rows()), ids=lambda cls: cls.__name__)
def test_read_of_each_native_name_records_a_native_node(cls: type) -> None:
    """R15.1, R15.3: no row falls back to an announcement node."""
    source = _sample(cls)
    for name in _native_rows()[cls]:
        frame = RecordingFrame()
        run_frame(frame, partial(read, source, name), evaluation=True)
        kinds = {node.kind for node in frame.sources}
        assert kinds == {"native"}, name


@pytest.mark.usefixtures("native_tracking")
def test_read_follows_an_override_that_does_not_read_the_native_property() -> None:
    """R15.3: the native node is recorded whatever the getter reads."""

    class Titled(ComponentVMOf[int]):
        @property
        def modeled_hint(self) -> str:
            return f"hint {self._model}"

    hub = MessageHub()
    doc = Titled(name="doc", model=1, modeled_hinter=str, **services(hub))
    reactive = probe(hub, lambda: read(doc, "modeled_hint"))
    doc.model = 2
    assert reactive.value == "hint 2"


# ── The switch ───────────────────────────────────────────────────────────────


def test_an_announcement_node_makes_the_sends_look_for_it_whatever_the_switch_does(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """R15.3: before the first node, a send with the switch off does nothing more."""
    for flag in ("_announcements_used", "active", "sends_tracked"):
        monkeypatch.setattr(native, flag, False)
    hub = MessageHub()
    legacy = Legacy(hub)
    legacy.bump()
    assert not native.sends_tracked
    reactive = probe(hub, lambda: read(legacy, "count"))
    assert native.sends_tracked
    legacy.bump()
    assert reactive.value == 2
    native._set_native_tracking(True)
    native._set_native_tracking(False)
    legacy.bump()
    assert reactive.value == 3


@pytest.mark.usefixtures("native_tracking_off")
def test_with_the_switch_off_read_makes_no_native_node() -> None:
    """Step 9: a native name is returned and not followed."""
    doc = ComponentVMOf[int](name="doc", model=1, **services())
    expansion = ExpandableState(True)
    for source, name, value in ((doc, "model", 1), (expansion, "is_expanded", True)):
        frame = RecordingFrame()
        assert run_frame(frame, partial(read, source, name), evaluation=True) == value
        assert frame.sources == []
    assert doc._reactive_state is None
    assert expansion._native_nodes is None
