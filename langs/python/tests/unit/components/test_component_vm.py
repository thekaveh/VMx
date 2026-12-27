"""Unit tests for ComponentVM and ComponentVMOf.

Tests verify:
- Constructor sets name, hint, type
- Lifecycle operations (construct/destruct/reconstruct/dispose)
- Status state machine and idempotency rules
- PropertyChangedMessage emission on model set
- modeled_hint recomputation
- Built-in commands (select/deselect predicates)
- Builder fluent API (BLD-001)
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from tests.schedulers import QueueScheduler
from vmx.components.builders import ComponentVMBuilder, ComponentVMOfBuilder
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.components.protocols import ViewModelType
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.construction_status_changed import (
    ConstructionStatusChangedMessage,
)
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub

# ---------------------------------------------------------------------------
# Fixtures
# ---------------------------------------------------------------------------


def make_hub() -> MessageHub:
    return MessageHub()


def _is_status_msg(m: object) -> bool:
    return isinstance(m, ConstructionStatusChangedMessage)


def make_dispatcher() -> RxDispatcher:
    return RxDispatcher.immediate()


def make_vm(name: str = "test-vm", hint: str = "") -> ComponentVM:
    """Build a non-modeled ComponentVM."""
    hub = make_hub()
    dispatcher = make_dispatcher()
    return ComponentVMBuilder().name(name).hint(hint).services(hub, dispatcher).build()


def make_vm_of(
    name: str = "test-vm",
    model: object = "initial",
    hint: str = "",
) -> tuple[ComponentVMOf[object], MessageHub]:
    """Build a ComponentVMOf[str] and return (vm, hub)."""
    hub = make_hub()
    dispatcher = make_dispatcher()
    vm = (
        ComponentVMOfBuilder[object]()
        .name(name)
        .hint(hint)
        .model(model)
        .services(hub, dispatcher)
        .build()
    )
    return vm, hub


class _ThrowingDisposeVM(ComponentVM):
    def _on_dispose(self) -> None:
        raise RuntimeError("dispose hook failure")


# ---------------------------------------------------------------------------
# ComponentVM (non-modeled) unit tests
# ---------------------------------------------------------------------------


class TestComponentVMIdentity:
    def test_name_set_correctly(self) -> None:
        vm = make_vm(name="my-vm")
        assert vm.name == "my-vm"

    def test_hint_set_correctly(self) -> None:
        vm = make_vm(hint="Some hint")
        assert vm.hint == "Some hint"

    def test_hint_defaults_to_empty(self) -> None:
        vm = make_vm()
        assert vm.hint == ""

    def test_type_is_component(self) -> None:
        vm = make_vm()
        assert vm.type == ViewModelType.COMPONENT

    def test_initial_status_is_destructed(self) -> None:
        vm = make_vm()
        assert vm.status == ConstructionStatus.DESTRUCTED

    def test_initial_is_constructed_false(self) -> None:
        vm = make_vm()
        assert vm.is_constructed is False


class TestComponentVMLifecycle:
    def test_construct_transitions_to_constructed(self) -> None:
        vm = make_vm()
        vm.construct()
        assert vm.status == ConstructionStatus.CONSTRUCTED
        assert vm.is_constructed is True

    def test_construct_emits_two_messages(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = ComponentVMBuilder().name("v").services(hub, dispatcher).build()
        messages: list[ConstructionStatusChangedMessage] = []
        hub.messages.subscribe(
            lambda m: messages.append(m) if _is_status_msg(m) else None  # type: ignore[arg-type]
        )
        vm.construct()
        statuses = [m.status for m in messages]
        assert ConstructionStatus.CONSTRUCTING in statuses
        assert ConstructionStatus.CONSTRUCTED in statuses
        ing_idx = statuses.index(ConstructionStatus.CONSTRUCTING)
        ed_idx = statuses.index(ConstructionStatus.CONSTRUCTED)
        assert ing_idx < ed_idx

    def test_construct_from_constructed_is_noop(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = ComponentVMBuilder().name("v").services(hub, dispatcher).build()
        vm.construct()
        messages: list[ConstructionStatusChangedMessage] = []
        hub.messages.subscribe(
            lambda m: messages.append(m) if _is_status_msg(m) else None  # type: ignore[arg-type]
        )
        vm.construct()  # no-op
        assert len(messages) == 0

    def test_destruct_transitions_to_destructed(self) -> None:
        vm = make_vm()
        vm.construct()
        vm.destruct()
        assert vm.status == ConstructionStatus.DESTRUCTED
        assert vm.is_constructed is False

    def test_destruct_from_destructed_is_noop(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = ComponentVMBuilder().name("v").services(hub, dispatcher).build()
        messages: list[ConstructionStatusChangedMessage] = []
        hub.messages.subscribe(
            lambda m: messages.append(m) if _is_status_msg(m) else None  # type: ignore[arg-type]
        )
        vm.destruct()  # no-op
        assert len(messages) == 0

    def test_reconstruct_emits_four_messages(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = ComponentVMBuilder().name("v").services(hub, dispatcher).build()
        vm.construct()
        messages: list[ConstructionStatusChangedMessage] = []
        hub.messages.subscribe(
            lambda m: messages.append(m) if _is_status_msg(m) else None  # type: ignore[arg-type]
        )
        vm.reconstruct()
        statuses = [m.status for m in messages]
        assert statuses == [
            ConstructionStatus.DESTRUCTING,
            ConstructionStatus.DESTRUCTED,
            ConstructionStatus.CONSTRUCTING,
            ConstructionStatus.CONSTRUCTED,
        ]

    def test_dispose_transitions_to_disposed(self) -> None:
        vm = make_vm()
        vm.dispose()
        assert vm.status == ConstructionStatus.DISPOSED

    def test_dispose_from_disposed_is_noop(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = ComponentVMBuilder().name("v").services(hub, dispatcher).build()
        vm.dispose()
        messages: list[ConstructionStatusChangedMessage] = []
        hub.messages.subscribe(
            lambda m: messages.append(m) if _is_status_msg(m) else None  # type: ignore[arg-type]
        )
        vm.dispose()  # no-op
        assert len(messages) == 0

    def test_throwing_dispose_hook_still_completes_base_streams(self) -> None:
        vm = _ThrowingDisposeVM(
            name="throwing",
            hint="",
            hub=make_hub(),
            dispatcher=make_dispatcher(),
        )
        completed: list[bool] = []
        vm.property_changed.subscribe(on_completed=lambda: completed.append(True))

        with pytest.raises(RuntimeError, match="dispose hook failure"):
            vm.dispose()

        assert vm.status == ConstructionStatus.DISPOSED
        assert completed == [True]
        vm.dispose()

    def test_throwing_terminal_command_observer_still_completes_base_teardown(self) -> None:
        vm = make_vm()
        select = vm.select_command
        deselect = vm.deselect_command

        def fail(_: object) -> None:
            raise RuntimeError("terminal observer failure")

        select.can_execute_changed.subscribe(fail)

        with pytest.raises(RuntimeError, match="terminal observer failure"):
            vm.dispose()

        assert vm.status is ConstructionStatus.DISPOSED
        assert vm._trigger_disposed is True
        assert select._disposed is True
        assert deselect._disposed is True
        vm.dispose()

    def test_construct_from_disposed_raises(self) -> None:
        vm = make_vm()
        vm.dispose()
        with pytest.raises(StatusTransitionError):
            vm.construct()

    def test_destruct_from_disposed_raises(self) -> None:
        vm = make_vm()
        vm.dispose()
        with pytest.raises(StatusTransitionError):
            vm.destruct()

    def test_is_constructed_invariant(self) -> None:
        vm = make_vm()
        assert vm.is_constructed == (vm.status == ConstructionStatus.CONSTRUCTED)
        vm.construct()
        assert vm.is_constructed == (vm.status == ConstructionStatus.CONSTRUCTED)
        vm.destruct()
        assert vm.is_constructed == (vm.status == ConstructionStatus.CONSTRUCTED)

    def test_on_construct_callback_invoked(self) -> None:
        calls: list[int] = []
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = (
            ComponentVMBuilder()
            .name("v")
            .services(hub, dispatcher)
            .on_construct(lambda: calls.append(1))
            .build()
        )
        vm.construct()
        assert len(calls) == 1

    def test_on_destruct_callback_invoked(self) -> None:
        calls: list[int] = []
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = (
            ComponentVMBuilder()
            .name("v")
            .services(hub, dispatcher)
            .on_destruct(lambda: calls.append(1))
            .build()
        )
        vm.construct()
        vm.destruct()
        assert len(calls) == 1


class TestComponentVMConcurrencyGuard:
    def test_concurrent_construct_raises(self) -> None:
        """Simulate re-entry during in-flight by setting _in_flight manually."""
        vm = make_vm()
        vm._in_flight = True
        vm._status = ConstructionStatus.DESTRUCTED
        with pytest.raises(StatusTransitionError):
            vm.construct()
        vm._in_flight = False

    def test_concurrent_destruct_raises(self) -> None:
        vm = make_vm()
        vm.construct()
        vm._in_flight = True
        with pytest.raises(StatusTransitionError):
            vm.destruct()
        vm._in_flight = False


class TestComponentVMCommands:
    def test_can_construct_true_from_destructed(self) -> None:
        vm = make_vm()
        assert vm.can_construct() is True

    def test_can_destruct_false_from_destructed(self) -> None:
        # can_destruct is True from Destructed (idempotent destruct is allowed)
        vm = make_vm()
        assert vm.can_destruct() is True

    def test_can_reconstruct_false_from_destructed(self) -> None:
        vm = make_vm()
        assert vm.can_reconstruct() is False

    def test_can_reconstruct_true_from_constructed(self) -> None:
        vm = make_vm()
        vm.construct()
        assert vm.can_reconstruct() is True

    def test_select_command_exists(self) -> None:
        vm = make_vm()
        assert vm.select_command is not None

    def test_reconstruct_command_exists(self) -> None:
        vm = make_vm()
        assert vm.reconstruct_command is not None


# ---------------------------------------------------------------------------
# ComponentVMOf unit tests
# ---------------------------------------------------------------------------


class TestComponentVMOfModel:
    def test_model_set_in_constructor(self) -> None:
        vm, _ = make_vm_of(model="hello")
        assert vm.model == "hello"

    def test_model_setter_updates_value(self) -> None:
        vm, _ = make_vm_of(model="old")
        vm.model = "new"
        assert vm.model == "new"

    def test_model_setter_same_value_no_message(self) -> None:
        vm, hub = make_vm_of(model="same")
        messages: list[PropertyChangedMessage] = []
        hub.messages.subscribe(
            lambda m: messages.append(m) if isinstance(m, PropertyChangedMessage) else None
        )
        vm.model = "same"
        prop_msgs = [m for m in messages if m.property_name == "model"]
        assert len(prop_msgs) == 0

    def test_model_setter_different_value_emits_message(self) -> None:
        vm, hub = make_vm_of(model="old")
        messages: list[PropertyChangedMessage] = []
        hub.messages.subscribe(
            lambda m: messages.append(m) if isinstance(m, PropertyChangedMessage) else None
        )
        vm.model = "new"
        prop_msgs = [m for m in messages if m.property_name == "model"]
        assert len(prop_msgs) == 1
        assert prop_msgs[0].sender is vm
        assert prop_msgs[0].sender_name == "test-vm"

    def test_model_setter_invokes_on_model_changed(self) -> None:
        calls: list[str] = []
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = (
            ComponentVMOfBuilder[str]()
            .name("v")
            .model("initial")
            .services(hub, dispatcher)
            .on_model_changed(lambda m: calls.append(m))
            .build()
        )
        vm.model = "updated"
        assert calls == ["updated"]

    def test_modeled_hint_default_empty(self) -> None:
        vm, _ = make_vm_of(model="x")
        assert vm.modeled_hint == ""

    def test_modeled_hint_computed_from_hinter(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = (
            ComponentVMOfBuilder[int]()
            .name("v")
            .model(7)
            .services(hub, dispatcher)
            .modeled_hinter(lambda n: f"id:{n}")
            .build()
        )
        assert vm.modeled_hint == "id:7"

    def test_modeled_hint_recomputed_on_model_change(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = (
            ComponentVMOfBuilder[int]()
            .name("v")
            .model(7)
            .services(hub, dispatcher)
            .modeled_hinter(lambda n: f"id:{n}")
            .build()
        )
        vm.model = 8
        assert vm.modeled_hint == "id:8"

    def test_modeled_hint_change_emits_message(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = (
            ComponentVMOfBuilder[int]()
            .name("v")
            .model(7)
            .services(hub, dispatcher)
            .modeled_hinter(lambda n: f"id:{n}")
            .build()
        )
        messages: list[PropertyChangedMessage] = []
        hub.messages.subscribe(
            lambda m: messages.append(m) if isinstance(m, PropertyChangedMessage) else None
        )
        vm.model = 8
        hint_msgs = [m for m in messages if m.property_name == "modeled_hint"]
        assert len(hint_msgs) == 1

    def test_type_is_component(self) -> None:
        vm, _ = make_vm_of()
        assert vm.type == ViewModelType.COMPONENT


# ---------------------------------------------------------------------------
# Builder tests
# ---------------------------------------------------------------------------


class TestComponentVMBuilder:
    def test_setter_returns_new_instance(self) -> None:
        b1 = ComponentVMBuilder()
        b2 = b1.name("x")
        assert b1 is not b2
        assert b1._name is None
        assert b2._name == "x"

    def test_missing_name_raises(self) -> None:
        from vmx.builders.exceptions import BuilderValidationError

        hub = make_hub()
        dispatcher = make_dispatcher()
        with pytest.raises(BuilderValidationError) as exc_info:
            ComponentVMBuilder().services(hub, dispatcher).build()
        assert exc_info.value.missing_field == "name"

    def test_missing_hub_raises(self) -> None:
        from vmx.builders.exceptions import BuilderValidationError

        with pytest.raises(BuilderValidationError) as exc_info:
            ComponentVMBuilder().name("v").build()
        assert exc_info.value.missing_field == "hub"

    def test_repeated_build_produces_distinct_vms(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        b = ComponentVMBuilder().name("v").hint("h").services(hub, dispatcher)
        vm_a = b.build()
        vm_b = b.build()
        assert vm_a is not vm_b
        assert vm_a.name == vm_b.name
        assert vm_a.hint == vm_b.hint

    def test_defaults_applied(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        vm = ComponentVMBuilder().name("v").services(hub, dispatcher).build()
        assert vm.hint == ""
        assert vm.type == ViewModelType.COMPONENT


class TestComponentVMOfBuilder:
    def test_missing_model_raises(self) -> None:
        from vmx.builders.exceptions import BuilderValidationError

        hub = make_hub()
        dispatcher = make_dispatcher()
        with pytest.raises(BuilderValidationError) as exc_info:
            ComponentVMOfBuilder().name("v").services(hub, dispatcher).build()
        assert exc_info.value.missing_field == "model"

    def test_setter_returns_new_instance(self) -> None:
        b1 = ComponentVMOfBuilder[str]()
        b2 = b1.name("x")
        assert b1 is not b2

    def test_repeated_build_distinct_vms(self) -> None:
        hub = make_hub()
        dispatcher = make_dispatcher()
        b = ComponentVMOfBuilder[str]().name("v").model("m").services(hub, dispatcher)
        vm_a = b.build()
        vm_b = b.build()
        assert vm_a is not vm_b
        assert vm_a.name == vm_b.name
        assert vm_a.model == vm_b.model


def test_builder_vm_type_overrides_reported_type() -> None:
    """The optional vm_type setter (spec/10 §2) overrides the reported type."""
    vm = (
        ComponentVMOfBuilder[str]()
        .name("typed")
        .model("m")
        .vm_type(ViewModelType.AGGREGATE)
        .with_null_services()
        .build()
    )
    assert vm.type is ViewModelType.AGGREGATE


def test_dispose_during_inflight_background_construct_does_not_resurrect() -> None:
    """spec/02 invariant 3: Disposed is terminal even against scheduled work."""
    from reactivex.scheduler import ImmediateScheduler

    bg = QueueScheduler()
    dispatcher = RxDispatcher(ImmediateScheduler(), bg)
    hub: MessageHub = MessageHub()
    hook_calls: list[None] = []
    vm = (
        ComponentVMBuilder()
        .name("bgvm")
        .services(hub, dispatcher)
        .background(True)
        .on_construct(lambda: hook_calls.append(None))
        .build()
    )

    statuses: list[ConstructionStatus] = []
    hub.messages.subscribe(
        lambda m: (
            statuses.append(m.status) if isinstance(m, ConstructionStatusChangedMessage) else None
        )
    )

    vm.construct()  # CONSTRUCTING emitted; work deferred
    vm.dispose()  # terminal before the background work runs
    bg.run_all()  # the scheduled work must now no-op

    assert vm.status is ConstructionStatus.DISPOSED
    assert ConstructionStatus.CONSTRUCTED not in statuses
    assert statuses[-1] is ConstructionStatus.DISPOSED
    # The scheduled work itself must be skipped, not merely silenced by the
    # _set_status terminal guard (pins the background-skip guard in isolation).
    assert hook_calls == []


def test_set_is_current_after_dispose_is_silent_noop() -> None:
    """VMX-006: setting is_current on a disposed VM leaks no PropertyChangedMessage.

    spec/02 invariant 3 — Disposed is terminal: a property change on a disposed
    VM is a silent no-op (no hub PropertyChangedMessage, no property_changed emit),
    mirroring Swift.
    """
    hub = make_hub()
    dispatcher = make_dispatcher()
    vm = ComponentVMBuilder().name("v").services(hub, dispatcher).build()
    vm.construct()
    vm.dispose()

    messages: list[PropertyChangedMessage] = []
    hub.messages.subscribe(
        lambda m: messages.append(m) if isinstance(m, PropertyChangedMessage) else None
    )

    if vm._commit_is_current(True):
        vm._publish_is_current()

    is_current_msgs = [m for m in messages if m.property_name == "is_current"]
    assert is_current_msgs == []
    assert vm.is_current is False


class TestComponentVMOfModelEquality:
    """The optional model equality (spec/05 §3.4, CVM-017) on each construction path."""

    @staticmethod
    def _same_id_equals(
        calls: list[tuple[tuple[int, str], tuple[int, str]]],
    ) -> Callable[[tuple[int, str], tuple[int, str]], bool]:
        def equals(current: tuple[int, str], candidate: tuple[int, str]) -> bool:
            calls.append((current, candidate))
            return current[0] == candidate[0]

        return equals

    @staticmethod
    def _property_messages(hub: MessageHub) -> list[PropertyChangedMessage]:
        messages: list[PropertyChangedMessage] = []
        hub.messages.subscribe(
            lambda m: messages.append(m) if isinstance(m, PropertyChangedMessage) else None
        )
        return messages

    def test_constructor_option_makes_an_equal_candidate_silent(self) -> None:
        calls: list[tuple[tuple[int, str], tuple[int, str]]] = []
        hub = make_hub()
        vm = ComponentVMOf(
            name="v",
            model=(1, "first"),
            model_equals=self._same_id_equals(calls),
            hub=hub,
            dispatcher=make_dispatcher(),
        )
        messages = self._property_messages(hub)

        vm.model = (1, "second")
        assert vm.model == (1, "first")
        assert calls == [((1, "first"), (1, "second"))]
        assert messages == []

        vm.model = (2, "third")
        assert vm.model == (2, "third")
        assert calls[-1] == ((1, "first"), (2, "third"))
        assert [m.property_name for m in messages] == ["model"]

    def test_create_passes_the_option_through(self) -> None:
        calls: list[tuple[tuple[int, str], tuple[int, str]]] = []
        hub = make_hub()
        vm = ComponentVMOf.create(
            name="c",
            model=(1, "first"),
            model_equals=self._same_id_equals(calls),
            hub=hub,
            dispatcher=make_dispatcher(),
        )
        messages = self._property_messages(hub)

        vm.model = (1, "second")
        assert calls == [((1, "first"), (1, "second"))]
        assert messages == []
        assert vm.model == (1, "first")

    def test_builder_step_returns_a_new_builder_and_passes_the_option(self) -> None:
        calls: list[tuple[tuple[int, str], tuple[int, str]]] = []
        base = ComponentVMOfBuilder[tuple[int, str]]().name("b").model((1, "first"))
        with_equality = base.model_equals(self._same_id_equals(calls))
        assert with_equality is not base

        plain_hub = make_hub()
        equal_hub = make_hub()
        plain = base.services(plain_hub, make_dispatcher()).build()
        equal = with_equality.services(equal_hub, make_dispatcher()).build()
        plain_messages = self._property_messages(plain_hub)
        equal_messages = self._property_messages(equal_hub)

        plain.model = (1, "second")
        assert plain.model == (1, "second")
        assert len(plain_messages) == 1
        assert calls == []

        equal.model = (1, "second")
        assert equal.model == (1, "first")
        assert calls == [((1, "first"), (1, "second"))]
        assert equal_messages == []

    def test_construction_and_republish_do_not_call_the_equality(self) -> None:
        calls: list[tuple[tuple[int, str], tuple[int, str]]] = []
        vm = (
            ComponentVMOfBuilder[tuple[int, str]]()
            .name("quiet")
            .model((1, "first"))
            .model_equals(self._same_id_equals(calls))
            .services(make_hub(), make_dispatcher())
            .build()
        )
        vm.republish_model()
        assert calls == []

    def test_disposed_setter_is_a_silent_noop_and_skips_the_equality(self) -> None:
        calls: list[tuple[tuple[int, str], tuple[int, str]]] = []
        vm = (
            ComponentVMOfBuilder[tuple[int, str]]()
            .name("gone")
            .model((1, "first"))
            .model_equals(self._same_id_equals(calls))
            .services(make_hub(), make_dispatcher())
            .build()
        )
        vm.dispose()
        vm.model = (2, "second")
        assert calls == []
        assert vm.model == (1, "first")

    def test_throwing_equality_reaches_the_caller_and_leaves_the_model_unchanged(self) -> None:
        class EqualityError(Exception):
            pass

        def failing(current: str, candidate: str) -> bool:
            raise EqualityError(candidate)

        hub = make_hub()
        callbacks: list[str] = []
        vm = (
            ComponentVMOfBuilder[str]()
            .name("t")
            .model("old")
            .modeled_hinter(lambda m: f"hint:{m}")
            .on_model_changed(callbacks.append)
            .model_equals(failing)
            .services(hub, make_dispatcher())
            .build()
        )
        messages = self._property_messages(hub)

        with pytest.raises(EqualityError):
            vm.model = "new"

        assert vm.model == "old"
        assert vm.modeled_hint == "hint:old"
        assert messages == []
        assert callbacks == []


class _LoggingDisposeVM(ComponentVM):
    log: list[str]

    def _on_dispose(self) -> None:
        self.log.append(f"hook:{self.status.name}")


class TestDisposeHookOrder:
    def test_dispose_hook_runs_after_the_disposed_publication(self) -> None:
        hub = make_hub()
        vm = _LoggingDisposeVM(name="logging", hint="", hub=hub, dispatcher=make_dispatcher())
        vm.log = []

        def on_message(message: object) -> None:
            if isinstance(message, ConstructionStatusChangedMessage):
                vm.log.append(f"message:{message.status.name}")

        hub.messages.subscribe(on_message)
        vm.construct()
        vm.log.clear()
        vm.dispose()
        assert vm.log == ["message:DISPOSED", "hook:DISPOSED"]
