"""Conformance tests: CVM-001..011 and CVM-014..017.

The LIFE-001..010, 012 and PROP-001..004 ids each own a single self-contained
test in test_lifecycle.py / test_property_change.py respectively; this file no
longer hosts duplicate (double-counted) copies of them (VMX-055).
"""

from __future__ import annotations

import dataclasses
import threading
from collections.abc import Callable

import pytest

from vmx import observe_property
from vmx.commands.relay_command import RelayCommand
from vmx.components.base import _ComponentVMBase
from vmx.components.builders import (
    ComponentVMBuilder,
    ComponentVMOfBuilder,
    ReadonlyComponentVMOfBuilder,
)
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.components.protocols import ViewModelType
from vmx.composites.builders import CompositeVMBuilder
from vmx.forwarding.component import ForwardingComponentVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub

# ---------------------------------------------------------------------------
# Shared helpers
# ---------------------------------------------------------------------------


def _hub() -> MessageHub:
    return MessageHub()


def _dispatcher() -> RxDispatcher:
    return RxDispatcher.immediate()


def _build_vm(name: str = "vm1") -> tuple[ComponentVM, MessageHub]:
    """Return (ComponentVM, hub)."""
    hub = _hub()
    dispatcher = _dispatcher()
    vm = ComponentVMBuilder().name(name).services(hub, dispatcher).build()
    return vm, hub


def _build_vm_of(
    name: str = "vm1",
    model: object = "m1",
) -> tuple[ComponentVMOf[object], MessageHub]:
    """Return (ComponentVMOf, hub)."""
    hub = _hub()
    dispatcher = _dispatcher()
    vm = ComponentVMOfBuilder[object]().name(name).model(model).services(hub, dispatcher).build()
    return vm, hub


def _status_messages(hub: MessageHub) -> list[ConstructionStatusChangedMessage]:
    """Subscribe and return a list that accumulates ConstructionStatusChangedMessages."""
    collected: list[ConstructionStatusChangedMessage] = []
    hub.messages.subscribe(
        lambda m: collected.append(m) if isinstance(m, ConstructionStatusChangedMessage) else None
    )
    return collected


def _prop_messages(hub: MessageHub) -> list[PropertyChangedMessage]:
    """Subscribe and return a list that accumulates PropertyChangedMessages."""
    collected: list[PropertyChangedMessage] = []
    hub.messages.subscribe(
        lambda m: collected.append(m) if isinstance(m, PropertyChangedMessage) else None
    )
    return collected


# ===========================================================================
# CVM-001 — Construct emits ConstructionStatusChangedMessage(Constructed)
# ===========================================================================


@pytest.mark.conformance("CVM-001")
def test_CVM_001_construct_emits_status_messages() -> None:
    """CVM-001: construct() emits exactly Constructing then Constructed messages."""
    vm, hub = _build_vm()
    msgs = _status_messages(hub)
    vm.construct()

    statuses = [m.status for m in msgs]
    # Spec LIFE-001: subscriber observes exactly TWO messages in order.
    assert statuses == [
        ConstructionStatus.CONSTRUCTING,
        ConstructionStatus.CONSTRUCTED,
    ], f"Expected exactly [Constructing, Constructed]; got {statuses}"
    assert vm.is_constructed is True


# ===========================================================================
# CVM-002 — Modeled component fires PropertyChanged("Model") on set
# ===========================================================================


@pytest.mark.conformance("CVM-002")
def test_CVM_002_modeled_component_fires_property_changed_on_set() -> None:
    """CVM-002: setting model to a different value emits PropertyChangedMessage('model')."""
    vm, hub = _build_vm_of(model="m1")
    msgs = _prop_messages(hub)
    vm.model = "m2"

    model_msgs = [m for m in msgs if m.property_name == "model"]
    assert len(model_msgs) == 1
    assert model_msgs[0].sender is vm
    assert model_msgs[0].property_name == "model"


# ===========================================================================
# CVM-003 — ReadonlyComponentVM has no Model setter
# ===========================================================================


@pytest.mark.conformance("CVM-003")
def test_CVM_003_readonly_has_no_model_setter() -> None:
    """CVM-003: ReadonlyComponentVMOf exposes no public model setter."""
    from vmx.components.builders import ReadonlyComponentVMOfBuilder

    hub = _hub()
    dispatcher = _dispatcher()

    vm = (
        ReadonlyComponentVMOfBuilder[str]()
        .name("ro-vm")
        .model("m1")
        .services(hub, dispatcher)
        .build()
    )

    # Verify value is correct.
    assert vm.model == "m1"

    # Verify there is no setter on the property descriptor.
    prop = type(vm).__dict__.get("model")
    assert prop is not None
    assert prop.fset is None, "ReadonlyComponentVMOf.model must NOT have a setter"


# ===========================================================================
# CVM-004 — ModeledHint recomputes when Model changes
# ===========================================================================


@pytest.mark.conformance("CVM-004")
def test_CVM_004_modeled_hint_recomputes_on_model_change() -> None:
    """CVM-004: modeled_hint is recomputed when model changes, emitting a message."""

    class _M:
        def __init__(self, id_: int) -> None:
            self.id = id_

    hub = _hub()
    dispatcher = _dispatcher()
    m1 = _M(7)
    m2 = _M(8)
    vm = (
        ComponentVMOfBuilder[_M]()
        .name("v")
        .model(m1)
        .services(hub, dispatcher)
        .modeled_hinter(lambda m: f"hint:{m.id}")
        .build()
    )

    msgs = _prop_messages(hub)
    vm.model = m2

    assert vm.modeled_hint == "hint:8"
    hint_msgs = [m for m in msgs if m.property_name == "modeled_hint"]
    assert len(hint_msgs) == 1, "Expected one PropertyChangedMessage('modeled_hint')"


# ===========================================================================
# CVM-005 — Name and Hint are immutable post-construction
# ===========================================================================


@pytest.mark.conformance("CVM-005")
def test_CVM_005_name_and_hint_immutable() -> None:
    """CVM-005: name and hint have no public setter; values are stable."""
    hub = _hub()
    dispatcher = _dispatcher()
    vm = (
        ComponentVMOfBuilder[str]()
        .name("orig")
        .hint("h")
        .model("m")
        .services(hub, dispatcher)
        .build()
    )

    # Verify readable values.
    assert vm.name == "orig"
    assert vm.hint == "h"

    # Verify no setter on the property descriptors.
    name_prop = type(vm).__dict__.get("name")
    hint_prop = type(vm).__dict__.get("hint")
    # Properties inherited from base — walk MRO.
    if name_prop is None:
        for cls in type(vm).__mro__:
            if "name" in cls.__dict__:
                name_prop = cls.__dict__["name"]
                break
    if hint_prop is None:
        for cls in type(vm).__mro__:
            if "hint" in cls.__dict__:
                hint_prop = cls.__dict__["hint"]
                break
    assert name_prop is not None
    assert hint_prop is not None
    assert getattr(name_prop, "fset", None) is None, "name must NOT have a setter"
    assert getattr(hint_prop, "fset", None) is None, "hint must NOT have a setter"


# ===========================================================================
# CVM-006 — SelectCommand can_execute reflects selection state
# ===========================================================================


@pytest.mark.conformance("CVM-006")
def test_CVM_006_select_command_predicate() -> None:
    """CVM-006: SelectCommand.can_execute() reflects current/parent state."""

    # Build a minimal parent stub. Represents a selection-supporting composite
    # (groups, which do not support child selection, set this False — VMX-077).
    class _FakeParent:
        supports_child_selection = True

        def __init__(self) -> None:
            self.current_child: object | None = None

        def select_child(self, vm: object) -> None:
            self.current_child = vm

        def deselect_child(self, vm: object) -> None:
            if self.current_child is vm:
                self.current_child = None

    vm, _ = _build_vm()
    parent = _FakeParent()
    vm._parent = parent  # type: ignore[assignment]  # duck-typed stub, not a _ParentCompositeVM
    vm.construct()

    # With parent set and no current: can_select should be True.
    assert vm.can_select() is True
    assert vm.select_command.can_execute() is True

    # After select: can_select should be False.
    vm.select()
    assert parent.current_child is vm
    assert vm.can_select() is False
    assert vm.select_command.can_execute() is False


class _NotificationProbeVM(_ComponentVMBase):
    def __init__(self, hub: MessageHub) -> None:
        super().__init__(name="probe", hint="", hub=hub, dispatcher=_dispatcher())
        self._value = 0

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.COMPONENT

    @property
    def value(self) -> int:
        return self._value

    @value.setter
    def value(self, value: int) -> None:
        if self._value == value:
            return
        self._value = value
        self._notify_property_changed("value")

    def emit_value_notification(self) -> None:
        self._notify_property_changed("value")

    def raise_local_value_notification(self) -> None:
        self._raise_property_changed("value")


@pytest.mark.conformance("CVM-007")
def test_CVM_007_notification_helper_emits_hub_then_local_once() -> None:
    hub = _hub()
    vm = _NotificationProbeVM(hub)
    trace: list[str] = []
    hub.messages.subscribe(
        lambda message: (
            trace.append(f"hub:{vm.value}")
            if isinstance(message, PropertyChangedMessage) and message.property_name == "value"
            else None
        )
    )
    vm.property_changed.subscribe(lambda name: trace.append(f"local:{name}:{vm.value}"))

    vm.value = 7

    assert trace == ["hub:7", "local:value:7"]


def test_notification_helper_preserves_hub_failure_before_local_failure() -> None:
    class HubFailureError(RuntimeError):
        pass

    class LocalFailureError(RuntimeError):
        pass

    trace: list[str] = []

    class ThrowingHub(MessageHub):
        def send(self, message: object) -> None:
            trace.append("hub")
            raise HubFailureError("hub-first")

    hub = ThrowingHub()
    vm = _NotificationProbeVM(hub)

    def fail_local(_: str) -> None:
        trace.append("local")
        raise LocalFailureError("local-second")

    vm.property_changed.subscribe(fail_local)

    with pytest.raises(HubFailureError, match="hub-first"):
        vm.emit_value_notification()

    assert trace == ["hub", "local"]


@pytest.mark.conformance("CVM-007")
def test_CVM_007_deferred_delivery_and_reentrant_disposal_complete_pair() -> None:
    batched_hub = _hub()
    batched_vm = _NotificationProbeVM(batched_hub)
    batched_trace: list[str] = []
    batched_hub.messages.subscribe(
        lambda message: (
            batched_trace.append("hub")
            if isinstance(message, PropertyChangedMessage) and message.property_name == "value"
            else None
        )
    )
    batched_vm.property_changed.subscribe(
        lambda name: batched_trace.append("local") if name == "value" else None
    )

    with batched_hub.batch():
        batched_vm.value = 7

    assert batched_trace == ["local", "hub"]

    disposing_hub = _hub()
    disposing_vm = _NotificationProbeVM(disposing_hub)
    disposing_trace: list[str] = []

    def dispose_from_hub(message: object) -> None:
        if isinstance(message, PropertyChangedMessage) and message.property_name == "value":
            disposing_trace.append("hub")
            disposing_vm.dispose()

    disposing_hub.messages.subscribe(dispose_from_hub)
    disposing_vm.property_changed.subscribe(
        lambda name: disposing_trace.append("local") if name == "value" else None
    )

    disposing_vm.value = 7

    assert disposing_trace == ["hub", "local"]


@pytest.mark.conformance("CVM-008")
def test_CVM_008_equality_guard_suppresses_both_channels() -> None:
    hub = _hub()
    vm = _NotificationProbeVM(hub)
    hub_names: list[str] = []
    local_names: list[str] = []
    hub.messages.subscribe(
        lambda message: (
            hub_names.append(message.property_name)
            if isinstance(message, PropertyChangedMessage)
            else None
        )
    )
    vm.property_changed.subscribe(local_names.append)

    vm.value = 7
    vm.value = 7

    assert hub_names == ["value"]
    assert local_names == ["value"]


@pytest.mark.conformance("CVM-009")
def test_CVM_009_notification_helper_is_inert_after_disposal() -> None:
    hub = _hub()
    vm = _NotificationProbeVM(hub)
    hub_names: list[str] = []
    local_names: list[str] = []
    hub.messages.subscribe(
        lambda message: (
            hub_names.append(message.property_name)
            if isinstance(message, PropertyChangedMessage)
            else None
        )
    )
    vm.property_changed.subscribe(local_names.append)
    vm.dispose()
    hub_names.clear()
    local_names.clear()

    vm.emit_value_notification()
    # The local-only primitive is inert after disposal too (ADR-0223).
    vm.raise_local_value_notification()

    assert hub_names == []
    assert local_names == []


@pytest.mark.conformance("CVM-010")
def test_CVM_010_modeled_components_explicitly_republish_retained_model() -> None:
    class ReferenceModel:
        def __init__(self, value: int) -> None:
            self.value = value
            self.equality_calls = 0

        def __eq__(self, other: object) -> bool:
            self.equality_calls += 1
            return isinstance(other, ReferenceModel) and self.value == other.value

    model = ReferenceModel(7)
    hinter_calls = 0
    callback_calls = 0

    def hinter(value: ReferenceModel) -> str:
        nonlocal hinter_calls
        hinter_calls += 1
        return f"hint:{value.value}"

    def on_model_changed(_value: ReferenceModel) -> None:
        nonlocal callback_calls
        callback_calls += 1

    hub = _hub()
    vm = (
        ComponentVMOfBuilder[ReferenceModel]()
        .name("writable")
        .model(model)
        .modeled_hinter(hinter)
        .on_model_changed(on_model_changed)
        .services(hub, _dispatcher())
        .build()
    )
    hint = vm.modeled_hint
    hinter_calls_after_build = hinter_calls
    equality_calls_before_republish = model.equality_calls
    trace: list[str] = []
    hub.messages.subscribe(
        lambda message: (
            trace.append("hub:model")
            if isinstance(message, PropertyChangedMessage)
            and message.property_name == "model"
            and message.sender is vm
            else None
        )
    )
    vm.property_changed.subscribe(
        lambda name: trace.append("local:model") if name == "model" else None
    )

    vm.republish_model()

    assert vm.model is model
    assert vm.modeled_hint == hint
    assert hinter_calls == hinter_calls_after_build
    assert model.equality_calls == equality_calls_before_republish
    assert callback_calls == 0
    assert trace == ["hub:model", "local:model"]

    trace.clear()
    vm.model = model
    assert trace == []

    replacement = ReferenceModel(8)
    trace.clear()
    vm.model = replacement

    assert vm.model is replacement
    assert vm.modeled_hint == "hint:8"
    assert hinter_calls == hinter_calls_after_build + 1
    assert callback_calls == 1
    assert model.equality_calls > equality_calls_before_republish
    assert trace == ["hub:model", "local:model"]

    readonly_hub = _hub()
    readonly_vm = (
        ReadonlyComponentVMOfBuilder[ReferenceModel]()
        .name("readonly")
        .model(model)
        .services(readonly_hub, _dispatcher())
        .build()
    )
    readonly_trace: list[str] = []
    readonly_hub.messages.subscribe(
        lambda message: (
            readonly_trace.append("hub:model")
            if isinstance(message, PropertyChangedMessage) and message.property_name == "model"
            else None
        )
    )
    readonly_vm.property_changed.subscribe(
        lambda name: readonly_trace.append("local:model") if name == "model" else None
    )

    readonly_vm.republish_model()

    assert readonly_vm.model is model
    assert readonly_trace == ["hub:model", "local:model"]

    wrapped_hub = _hub()
    wrapped = (
        ComponentVMOfBuilder[ReferenceModel]()
        .name("wrapped")
        .model(model)
        .services(wrapped_hub, _dispatcher())
        .build()
    )
    forwarding = ForwardingComponentVM(wrapped)
    forwarded_senders: list[object] = []
    forwarded_local: list[str] = []
    wrapped_hub.messages.subscribe(
        lambda message: (
            forwarded_senders.append(message.sender)
            if isinstance(message, PropertyChangedMessage) and message.property_name == "model"
            else None
        )
    )
    forwarding.property_changed.subscribe(forwarded_local.append)

    forwarding.republish_model()

    assert forwarded_senders == [wrapped]
    assert forwarded_local == ["model"]

    null_vm = (
        ComponentVMOfBuilder[ReferenceModel]()
        .name("null")
        .model(model)
        .with_null_services()
        .build()
    )
    null_local: list[str] = []
    null_vm.property_changed.subscribe(null_local.append)

    null_vm.republish_model()

    assert null_local == ["model"]

    disposed_hub = _hub()
    disposed_vm = (
        ComponentVMOfBuilder[ReferenceModel]()
        .name("disposed")
        .model(model)
        .services(disposed_hub, _dispatcher())
        .build()
    )
    disposed_hub_names: list[str] = []
    disposed_local: list[str] = []
    disposed_hub.messages.subscribe(
        lambda message: (
            disposed_hub_names.append(message.property_name)
            if isinstance(message, PropertyChangedMessage)
            else None
        )
    )
    disposed_vm.property_changed.subscribe(disposed_local.append)
    disposed_vm.dispose()
    disposed_hub_names.clear()
    disposed_local.clear()

    disposed_vm.republish_model()

    assert disposed_hub_names == []
    assert disposed_local == []

    reentrant_hub = _hub()
    reentrant_vm = (
        ComponentVMOfBuilder[ReferenceModel]()
        .name("reentrant")
        .model(model)
        .services(reentrant_hub, _dispatcher())
        .build()
    )
    reentered = False
    reentrant_trace: list[str] = []

    def reenter_once(message: object) -> None:
        nonlocal reentered
        if not isinstance(message, PropertyChangedMessage) or message.property_name != "model":
            return
        reentrant_trace.append("hub:model")
        if reentered:
            return
        reentered = True
        reentrant_vm.republish_model()

    reentrant_hub.messages.subscribe(reenter_once)
    reentrant_vm.property_changed.subscribe(
        lambda name: reentrant_trace.append("local:model") if name == "model" else None
    )

    reentrant_vm.republish_model()

    assert reentrant_trace == ["hub:model", "local:model", "hub:model", "local:model"]


# ===========================================================================
# CVM-011 — Selection commands re-raise CanExecuteChanged on selection inputs
# ===========================================================================


def _count_from_another_thread(read: Callable[[], int]) -> int | None:
    """Read on another thread. None when the read does not finish within five seconds.

    A read blocks while the calling thread holds the container's membership gate,
    so None means the subscriber ran under that gate (ADR-0242).
    """
    result: list[int] = []
    worker = threading.Thread(target=lambda: result.append(read()), daemon=True)
    worker.start()
    worker.join(timeout=5)
    return result[0] if result else None


@pytest.mark.conformance("CVM-011")
def test_CVM_011_selection_commands_renotify_on_selection_inputs() -> None:
    """CVM-011: select, the old child's deselect, add and remove re-raise the commands.

    A subscriber that reads its container from another thread sees the committed
    membership, so the notification runs with no container lock held (ADR-0242).
    """
    hub = _hub()
    dispatcher = _dispatcher()
    a = ComponentVMBuilder().name("a").services(hub, dispatcher).build()
    b = ComponentVMBuilder().name("b").services(hub, dispatcher).build()
    parent = (
        CompositeVMBuilder[ComponentVM]()
        .name("p")
        .services(hub, dispatcher)
        .children(lambda: [a, b])
        .build()
    )
    parent.construct()

    def record(command: RelayCommand) -> list[bool]:
        seen: list[bool] = []
        command.can_execute_changed.subscribe(lambda _: seen.append(command.can_execute()))
        return seen

    select_seen = record(a.select_command)
    deselect_seen = record(a.deselect_command)

    a.select()
    assert select_seen == [False]
    assert deselect_seen == [True]
    select_seen.clear()
    deselect_seen.clear()

    b.select()
    assert deselect_seen == [False]
    assert select_seen == [True]

    c = ComponentVMBuilder().name("c").services(hub, dispatcher).build()
    c.construct()
    added_seen = record(c.select_command)
    count_seen: list[int | None] = []
    c.select_command.can_execute_changed.subscribe(
        lambda _: count_seen.append(_count_from_another_thread(lambda: parent.count))
    )
    parent.add(c)
    assert added_seen == [True]
    assert count_seen == [3]
    added_seen.clear()
    count_seen.clear()

    parent.remove(c)
    assert added_seen == [False]
    assert count_seen == [2]

    # Teardown completes the selection subject and never disposes it, so a
    # racing emission is a silent no-op (ADR-0242 section 2.4).
    c.dispose()
    assert c._selection_trigger.is_disposed is False
    c._emit_selection_inputs()


# ===========================================================================
# CVM-014..016 — observe_property: a typed value stream of one property
# ===========================================================================


@pytest.mark.conformance("CVM-014")
def test_CVM_014_first_value_arrives_during_subscribe_and_changes_follow() -> None:
    """CVM-014: the current value is emitted before subscribe returns; a change emits it.

    A notification for another name emits nothing and does not read the property.
    """
    vm = _NotificationProbeVM(_hub())
    vm.value = 4
    reads: list[int] = []

    def read(probe: _NotificationProbeVM) -> int:
        reads.append(1)
        return probe.value

    seen: list[int] = []
    observe_property(vm, "value", read).subscribe(on_next=seen.append)
    assert seen == [4]

    vm.value = 7
    assert seen == [4, 7]

    reads_before_other = len(reads)
    vm._notify_property_changed("other")
    assert seen == [4, 7]
    assert len(reads) == reads_before_other
    vm.dispose()


@pytest.mark.conformance("CVM-015")
def test_CVM_015_unchanged_value_emits_nothing_and_custom_equality_suppresses() -> None:
    """CVM-015: an equal value emits nothing; a custom-equal value is suppressed."""
    vm = _NotificationProbeVM(_hub())
    seen: list[int] = []
    observe_property(vm, "value", equality=lambda a, b: abs(a - b) < 2).subscribe(
        on_next=seen.append
    )

    vm.emit_value_notification()
    vm.value = 1
    vm.value = 2

    assert seen == [0, 2]
    vm.dispose()


@pytest.mark.conformance("CVM-015")
def test_CVM_015_a_second_subscriber_starts_from_its_own_current_value() -> None:
    """CVM-015: each subscription keeps its own baseline."""
    vm = _NotificationProbeVM(_hub())
    first: list[int] = []
    second: list[int] = []
    observe_property(vm, "value").subscribe(on_next=first.append)

    vm.value = 3
    observe_property(vm, "value").subscribe(on_next=second.append)
    vm.value = 5

    assert first == [0, 3, 5]
    assert second == [3, 5]
    vm.dispose()


@pytest.mark.conformance("CVM-016")
def test_CVM_016_disposal_completes_the_stream_and_is_constructed_ends_false() -> None:
    """CVM-016: disposal completes the stream; is_constructed receives false before completion."""
    vm = _NotificationProbeVM(_hub())
    vm.construct()
    seen: list[bool] = []
    done: list[bool] = []
    observe_property(vm, "is_constructed").subscribe(
        on_next=seen.append, on_completed=lambda: done.append(True)
    )
    assert seen == [True]

    vm.dispose()

    assert seen == [True, False]
    assert done == [True]


@pytest.mark.conformance("CVM-016")
def test_CVM_016_a_late_subscription_completes_at_once_and_a_disposed_one_stays_silent() -> None:
    """CVM-016: a late subscription completes with no value; a disposed one stays silent."""
    vm = _NotificationProbeVM(_hub())
    first: list[int] = []
    observe_property(vm, "value").subscribe(on_next=first.append).dispose()
    vm.value = 9
    assert first == [0]

    vm.dispose()
    late: list[int] = []
    late_done: list[bool] = []
    observe_property(vm, "value").subscribe(
        on_next=late.append, on_completed=lambda: late_done.append(True)
    )

    assert late == []
    assert late_done == [True]


# ===========================================================================
# CVM-017 — a writable modeled leaf's model equality decides silent assignment
# ===========================================================================


@pytest.mark.conformance("CVM-017")
def test_CVM_017_an_equal_candidate_is_silent_and_an_unequal_one_notifies_once() -> None:
    """CVM-017: with equality on ``id`` alone, a same-id candidate is silent.

    Given a writable modeled component whose equality compares only ``id``, a new
    object with the same ``id`` and changed content emits nothing on either channel
    and leaves the model, its hint and the callback unchanged. A model with another
    ``id`` emits one model notification per channel and runs the callback once. The
    equality receives ``(current, candidate)``.
    """

    @dataclasses.dataclass(frozen=True)
    class Item:
        id: int
        label: str

    seen: list[tuple[Item, Item]] = []

    def same_id(current: Item, candidate: Item) -> bool:
        seen.append((current, candidate))
        return current.id == candidate.id

    callbacks: list[Item] = []
    hub = _hub()
    first = Item(1, "first")
    vm = (
        ComponentVMOfBuilder[Item]()
        .name("by-id")
        .model(first)
        .modeled_hinter(lambda item: f"hint:{item.label}")
        .on_model_changed(callbacks.append)
        .model_equals(same_id)
        .services(hub, _dispatcher())
        .build()
    )
    trace: list[str] = []
    hub.messages.subscribe(
        lambda message: (
            trace.append(f"hub:{message.property_name}")
            if isinstance(message, PropertyChangedMessage) and message.sender is vm
            else None
        )
    )
    vm.property_changed.subscribe(lambda name: trace.append(f"local:{name}"))

    same_id_new_content = Item(1, "second")
    vm.model = same_id_new_content

    assert trace == []
    assert vm.model is first
    assert vm.modeled_hint == "hint:first"
    assert callbacks == []
    assert seen == [(first, same_id_new_content)]

    replacement = Item(2, "third")
    vm.model = replacement

    assert vm.model is replacement
    assert vm.modeled_hint == "hint:third"
    assert callbacks == [replacement]
    assert seen == [(first, same_id_new_content), (first, replacement)]
    assert trace == ["hub:model", "local:model", "hub:modeled_hint", "local:modeled_hint"]
