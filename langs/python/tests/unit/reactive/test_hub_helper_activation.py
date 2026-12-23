"""Trigger (f): a hub helper activates the view-model that it names as the sender (R4.2 f).

The three helpers of spec 03 §7 activate the canonical identity of the sender,
at each subscription and with native tracking off. A sender that is no VMx
view-model activates nothing, and gets the same messages as before.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any
from unittest.mock import MagicMock

import pytest
import reactivex as rx
from reactivex import operators as ops
from reactivex.abc import DisposableBase
from reactivex.subject import Subject

from tests.unit.reactive.vm_support import Reader, Source, services
from vmx._reactive.activation import ActivatingObservable
from vmx.aggregates.aggregate_vm import AggregateVM2
from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.forwarding.component import ForwardingComponentVM
from vmx.groups.group_vm import GroupVM
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.messages.property_value_changed import property_value_changed_messages_for
from vmx.messages.subscribe_value import subscribe_value
from vmx.messages.when_property_changed import when_property_changed
from vmx.services.message_hub import MessageHub

#: Subscribes to changes of ``twice`` of a view-model; the values go to the list.
Helper = Callable[[Any, Any, list[Any]], DisposableBase]


def _when(hub: Any, sender: Any, seen: list[Any]) -> DisposableBase:
    return when_property_changed(hub, sender, "twice").subscribe(
        lambda message: seen.append(message.sender.twice)
    )


def _value(hub: Any, sender: Any, seen: list[Any]) -> DisposableBase:
    return property_value_changed_messages_for(hub, sender, "twice").subscribe(seen.append)


def _subscribe(_hub: Any, sender: Any, seen: list[Any]) -> DisposableBase:
    return subscribe_value(sender, lambda vm: vm.twice, lambda value, _previous: seen.append(value))


class Forwarded(ForwardingComponentVM[Any]):
    @property
    def twice(self) -> Any:
        wrapped: Any = self._wrapped
        return wrapped.twice


@pytest.mark.parametrize(
    "helper", [_when, _value, _subscribe], ids=["when", "value", "subscribe_value"]
)
@pytest.mark.parametrize("decorated", [False, True], ids=["plain", "decorated"])
def test_a_helper_activates_its_sender(helper: Helper, decorated: bool) -> None:
    """R4.2 f, R3.8: a computed of the sender is announced from the subscription on."""
    hub = MessageHub()
    source = Source(hub)
    reader = Reader(hub, source)
    wrapped: Any = reader
    sender: Any = Forwarded(wrapped) if decorated else reader
    seen: list[Any] = []
    source.set(n=2)
    assert not reader._reactive_activated
    helper(hub, sender, seen)
    assert reader._reactive_activated
    source.set(n=3)
    source.set(n=4)
    assert seen == [6, 8]


@pytest.mark.parametrize("helper", [_when, _value], ids=["when", "value"])
def test_a_helper_activates_at_the_subscription_not_at_the_call(helper: Helper) -> None:
    """R4.2 f: the streams stay cold."""
    hub = MessageHub()
    reader = Reader(hub, Source(hub))
    stream: rx.Observable[Any] = (
        when_property_changed(hub, reader, "twice")
        if helper is _when
        else property_value_changed_messages_for(hub, reader, "twice")
    )
    piped = stream.pipe(ops.map(lambda value: value))
    assert not reader._reactive_activated
    piped.subscribe()
    assert reader._reactive_activated


def test_subscribe_value_activates_before_its_first_read() -> None:
    """R4.2 f: the first read is memoized, so a baseline and a read evaluate once."""
    hub = MessageHub()
    reader = Reader(hub, Source(hub))
    subscribe_value(reader, lambda vm: vm.twice, lambda _value, _previous: None)
    assert reader.log == ["eval:reader:1"]


class Duck:
    """A plain sender: it has a hub, and no VMx base class."""

    twice = 2

    def __init__(self, hub: Any) -> None:
        self.hub = hub


class Disguised(Duck):
    """A sender that claims the class of a view-model, as a test double does."""

    def __init__(self, hub: Any) -> None:
        super().__init__(hub)
        self._status = "a double"

    @property  # type: ignore[misc]
    def __class__(self) -> type:
        return ComponentVM


class PlainHub:
    """A hub without the sender-keyed route of spec 03 §3.7."""

    def __init__(self) -> None:
        self.messages: Subject[Any] = Subject()

    def send(self, message: Any) -> None:
        self.messages.on_next(message)


@pytest.mark.parametrize("hub_type", [MessageHub, PlainHub])
def test_a_helper_accepts_any_sender(
    hub_type: Callable[[], Any], caplog: pytest.LogCaptureFixture
) -> None:
    """R4.2 f: a sender that is no view-model activates nothing and is no error."""
    hub = hub_type()
    mock = MagicMock(spec=ComponentVM)
    mock.hub = hub
    mock.twice = 2
    disguised = Disguised(hub)
    assert isinstance(disguised, ComponentVM)
    unbuilt: Any = ComponentVM.__new__(ComponentVM)
    for sender in (Duck(hub), mock, disguised, None, 7, "sender", Duck, (1, 2)):
        for helper in (_when, _value):
            seen: list[Any] = []
            subscription = helper(hub, sender, seen)
            hub.send(PropertyChangedMessage.create(sender, "sender", "other"))
            subscription.dispose()
            assert seen == []
    received: list[Any] = []
    for sender in (Duck(hub), mock, None, unbuilt):
        when_property_changed(hub, sender, "twice").subscribe(received.append)
        hub.send(PropertyChangedMessage.create(sender, "sender", "twice"))
    assert len(received) == 4
    values: list[Any] = []
    duck: Any = Duck(hub)
    subscribe_value(duck, lambda source: source.twice, lambda value, _old: values.append(value))
    duck.twice = 5
    hub.send(PropertyChangedMessage.create(duck, "sender", "twice"))
    assert values == [5]
    assert caplog.records == []


@pytest.mark.parametrize("helper", [_when, _value], ids=["when", "value"])
def test_a_helper_accepts_a_container_whose_initializer_has_not_run(
    helper: Helper, caplog: pytest.LogCaptureFixture
) -> None:
    """R4.2 f: such a sender is not activated; a later trigger does it."""

    class Double(CompositeVM[ComponentVM]):
        def __init__(self, hub: MessageHub) -> None:
            self.twice = 1
            self.subscription = helper(hub, self, seen)
            assert not self._reactive_activated
            super().__init__(name="double", **services(hub))

    hub = MessageHub()
    seen: list[Any] = []
    double = Double(hub)
    assert caplog.records == []
    double._notify_property_changed("twice")
    assert seen == [1]
    double.construct()
    assert double._reactive_activated


def test_a_helper_calls_no_override_of_a_container() -> None:
    """R4.2 f: the cascade lists the children itself, so it needs no member of the sender."""

    class Overriding:
        def snapshot(self) -> Any:
            raise AssertionError("snapshot() is not called")

        def components(self) -> Any:
            raise AssertionError("components() is not called")

    class Composite(Overriding, CompositeVM[ComponentVM]):
        pass

    class Group(Overriding, GroupVM[ComponentVM]):
        pass

    class Aggregate(Overriding, AggregateVM2[ComponentVM, ComponentVM]):
        def __getattr__(self, name: str) -> Any:
            raise AssertionError(f"{name} is not looked up")

    hub = MessageHub()
    rows = [ComponentVM(name="row", **services(hub)) for _ in range(4)]
    aggregate = Aggregate(
        name="aggregate",
        component_1=lambda: rows[0],
        component_2=lambda: rows[1],
        **services(hub),
    )
    aggregate._component1, aggregate._component2 = rows[0], rows[1]
    composite = Composite(name="composite", **services(hub))
    composite.add(rows[2])
    group = Group(name="group", **services(hub))
    group.add(rows[3])
    for sender in (aggregate, composite, group):
        assert not sender._reactive_activated
        when_property_changed(hub, sender, "twice").subscribe()
        assert sender._reactive_activated
    assert all(row._reactive_activated for row in rows)


def test_a_failing_activation_does_not_fail_the_subscription(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R4.2 f: a partly built container, as a test double makes, gets its messages."""

    class Partial(CompositeVM[ComponentVM]):
        def __init__(self, hub: MessageHub) -> None:
            ComponentVMBase.__init__(self, name="partial", **services(hub))

    hub = MessageHub()
    sender = Partial(hub)
    received: list[Any] = []
    when_property_changed(hub, sender, "twice").subscribe(received.append)
    hub.send(PropertyChangedMessage.create(sender, "partial", "twice"))
    assert len(received) == 1
    assert [getattr(record, "vmx_channel", None) for record in caplog.records] == ["ReactiveGraph"]


def test_a_view_model_that_registers_nothing_behaves_as_before() -> None:
    """R4.2 f: its activation announces nothing."""
    hub = MessageHub()
    vm = ComponentVM(name="vm", **services(hub))
    messages: list[Any] = []
    hub.messages.subscribe(messages.append)
    when_property_changed(hub, vm, "status").subscribe()
    assert messages == []
    assert vm._reactive_state is None


def test_a_helper_accepts_a_disposed_sender() -> None:
    """R4.3: a disposed view-model is not activated, and the subscription stays quiet."""
    hub = MessageHub()
    reader = Reader(hub, Source(hub))
    reader.dispose()
    when_property_changed(hub, reader, "twice").subscribe()
    assert not reader._reactive_activated


def test_a_baseline_that_reads_a_cold_observable_is_complete() -> None:
    """R4.1: the activation runs outside the current-thread trampoline of reactivex.

    Inside it, ``rx.of(...)`` delivers only after the subscription returned, so the
    baseline would take an empty sum.
    """

    class Summed(ComponentVM):
        def __init__(self, hub: MessageHub) -> None:
            super().__init__(name="summed", **services(hub))
            self._computed("total")

        @property
        def total(self) -> int:
            values: list[int] = []
            rx.of(1, 2, 3).subscribe(values.append)
            return sum(values)

    hub = MessageHub()
    summed = Summed(hub)
    when_property_changed(hub, summed, "total").subscribe()
    assert summed.total == 6


def test_the_stream_of_a_helper_takes_every_form_of_an_observer() -> None:
    """The wrapper passes the arguments of ``subscribe()`` on."""
    source: Subject[int] = Subject()
    stream = ActivatingObservable(None, source)
    log: list[object] = []
    stream.subscribe(log.append, log.append, lambda: log.append("done"))
    observer: Subject[int] = Subject()
    observer.subscribe(lambda value: log.append(("observer", value)))
    stream.subscribe(observer)
    stream.subscribe()
    source.on_next(1)
    source.on_completed()
    assert log == [1, ("observer", 1), "done"]
