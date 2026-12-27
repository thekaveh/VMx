"""Registration rules (R3.3, R3.8, R3.13, R7.3, R16.10, R19.11, R19.13).

The forwarding-decorator and drain cases of the prototype's ``rules.test.ts``
(its R9.5 case is #2129, its R12.8 case ``test_reactions``; the effect of its R3.8 case is
replaced by a computed read), the late-registration drain, labels, library
names, the modeled component bases and the development switch.
"""

from __future__ import annotations

import gc
import logging
import sys
from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.support import StubEffect
from tests.unit.reactive.vm_support import (
    Reader,
    Source,
    hub_names,
    hub_senders,
    is_activated,
    local_names,
    services,
    state_of,
)
from vmx._reactive.activation import activate
from vmx._reactive.development import development_diagnostics_for, set_development_diagnostics
from vmx._reactive.errors import ReactiveOverflowError
from vmx._reactive.registration import _library_names, _library_names_cache
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.components.readonly_component_vm import ReadonlyComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.forwarding.component import ForwardingComponentVM
from vmx.forwarding.composite import ForwardingCompositeVM
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub
from vmx.services.null_message_hub import NullMessageHub

# ── R3.8 forwarding decorators ───────────────────────────────────────────────


class Doubling(ForwardingComponentVM[int]):
    """A decorator with its own state ``level`` and computed ``doubled`` over a source."""

    level: int

    def __init__(self, wrapped: ComponentVMOf[int], source: Source) -> None:
        super().__init__(wrapped)
        self.source = source
        self.log: list[str] = []
        self.write = self._observable(level=1)
        self._computed("doubled")

    @property
    def doubled(self) -> int:
        self.log.append("eval")
        return self.source.n * 2 * self.level


def _wrapped(hub: MessageHub, name: str = "wrapped") -> ComponentVMOf[int]:
    return ComponentVMOf(name=name, model=1, **services(hub))


def test_r3_8_a_decorator_computed_activates_through_the_wrapped_vm_which_is_the_sender() -> None:
    """R3.8, ADR-0221: activation follows the identity; announcements name the wrapped VM."""
    hub = MessageHub()
    source = Source(hub)
    wrapped = _wrapped(hub)
    decorator = Doubling(wrapped, source)
    senders = hub_senders(hub)
    local = local_names(wrapped)
    assert decorator.log == []
    decorator.construct()
    assert is_activated(wrapped) and is_activated(decorator)
    assert decorator.log == ["eval"]
    assert senders == []
    source.set(n=5)
    assert senders == [(source, "n"), (wrapped, "doubled")]
    decorator.write(level=2)
    assert senders[2:] == [(wrapped, "level"), (wrapped, "doubled")]
    assert decorator.doubled == 20
    assert [name for name in local if name not in ("status", "is_constructed")] == [
        "doubled",
        "level",
        "doubled",
    ]
    decorator.dispose()
    source.set(n=6)
    assert senders[-1] == (source, "n")
    assert decorator.doubled == 20


def test_r3_8_a_decorator_and_its_wrapped_vm_have_their_own_names() -> None:
    """R3.8: separate name spaces, labels and activation flags; one lifecycle."""
    hub = MessageHub()
    source = Source(hub)

    class Wrapped(ComponentVMOf[int]):
        level: int

        def __init__(self) -> None:
            super().__init__(name="wrapped", model=1, **services(hub))
            self.write = self._observable(level=7)

    wrapped = Wrapped()
    decorator = Doubling(wrapped, source)
    assert (wrapped.level, decorator.level) == (7, 1)
    assert state_of(decorator).label == "Doubling(wrapped)"
    assert state_of(wrapped).label == "Wrapped(wrapped)"
    assert state_of(decorator).identity is wrapped
    with pytest.raises(RuntimeError, match=r"^Doubling\(wrapped\): 'level' is already registered"):
        decorator._observable(level=2)
    with pytest.raises(RuntimeError, match=r"'model' is a member of a VMx library class"):
        decorator._computed("model")


def _late_trigger(name: str, hub: MessageHub) -> tuple[ComponentVMOf[int], Callable[[Any], None]]:
    """A Constructed, activated wrapped VM and the trigger *name* that reaches it again."""
    wrapped = _wrapped(hub)
    container: CompositeVM[Any] = CompositeVM(name="container", **services(hub))
    if name == "walk":
        container.add(wrapped)
        activate(container)
    if name == "cascade":
        container.add(wrapped)
    if name == "attach":
        activate(container)
    wrapped.construct()
    triggers: dict[str, Callable[[Any], None]] = {
        "construct": lambda _decorator: wrapped.construct(),
        "reconstruct": lambda _decorator: wrapped.reconstruct(),
        "subscribe": lambda decorator: decorator.property_changed.subscribe(lambda _name: None),
        "activate-identity": lambda _decorator: activate(wrapped),
        "activate-decorator": lambda decorator: activate(decorator),
        "walk": lambda _decorator: container.construct(),
        "cascade": lambda _decorator: activate(container),
        "attach": lambda decorator: container.add(decorator),
    }
    return wrapped, triggers[name]


@pytest.mark.parametrize(
    "trigger",
    [
        "construct",
        "reconstruct",
        "subscribe",
        "activate-identity",
        "activate-decorator",
        "walk",
        "cascade",
        "attach",
    ],
)
def test_r3_8_a_decorator_made_after_its_identity_activated_activates_at_the_next_trigger(
    trigger: str,
) -> None:
    """R3.8, R4.3, R4.5: never inside the decorator's ``__init__``; at the identity's next trigger.

    The triggers: a construct of the Constructed identity, its reconstruct, a
    subscription, ``activate`` of either, a container's construct walk that skips
    the Constructed identity, the cascade of a container that reaches it, and an
    attach to an activated container.
    """
    hub = MessageHub()
    source = Source(hub)
    wrapped, fire = _late_trigger(trigger, hub)
    assert is_activated(wrapped)
    decorator = Doubling(wrapped, source)
    assert decorator.log == [], "no baseline in the decorator's constructor (R4.5)"
    assert not is_activated(decorator)
    fire(decorator)
    assert is_activated(decorator)
    assert decorator.log == ["eval"]
    names = hub_names(hub)
    source.set(n=3)
    assert names == ["source.n", "wrapped.doubled"]


def test_r3_8_a_decorator_follows_the_disposal_of_its_identity() -> None:
    """R3.4, R3.8, R4.3: registration and activation of a decorator follow its identity."""
    hub = MessageHub()
    source = Source(hub)
    wrapped = _wrapped(hub)
    early = Doubling(wrapped, source)
    wrapped.dispose()
    activate(early)
    assert not is_activated(early)
    late = Doubling(wrapped, source)
    assert late._reactive_state is None
    late.write(level=3)
    assert early.log == late.log == []


def test_r3_8_the_weak_list_of_decorators_drops_released_ones() -> None:
    """R3.8: the identity holds its decorators weakly and prunes them when one joins."""
    hub = MessageHub()
    source = Source(hub)
    wrapped = _wrapped(hub)
    kept = Doubling(wrapped, source)
    for _ in range(3):
        Doubling(wrapped, source)
    gc.collect()
    Doubling(wrapped, source)
    assert len(state_of(wrapped).decorators) == 2
    gc.collect()
    assert state_of(wrapped).take_decorators() == [kept]
    assert len(state_of(wrapped).decorators) == 1


def test_r3_8_a_forwarding_composite_and_a_nested_decorator_register_too() -> None:
    """R3.8: ``ForwardingCompositeVM`` and a decorator of a decorator follow the same identity."""
    hub = MessageHub()
    source = Source(hub)
    inner: CompositeVM[Reader] = CompositeVM(name="inner", **services(hub))
    inner.add(Reader(hub, source, "child"))

    class Counting(ForwardingCompositeVM[Reader]):
        def __init__(self, wrapped: Any) -> None:
            super().__init__(wrapped)
            self._computed("scaled")

        @property
        def scaled(self) -> int:
            return source.n * 3

    outer = Counting(Counting(inner))
    assert state_of(outer).identity is inner
    senders = hub_senders(hub)
    outer.construct()
    source.set(n=2)
    assert senders == [
        (source, "n"),
        (inner.snapshot()[0], "twice"),
        (inner, "scaled"),
        (inner, "scaled"),
    ]


def test_r3_3_a_refused_first_registration_on_a_decorator_leaves_no_record() -> None:
    """R3.3, R3.8: the checks run first, so the decorator joins no identity and waits for none."""
    hub = MessageHub()
    wrapped = _wrapped(hub)
    wrapped.construct()

    class Bad(ForwardingComponentVM[int]):
        pass

    decorator = Bad(wrapped)
    with pytest.raises(RuntimeError, match=r"^Bad\(wrapped\): 'missing' is not a property"):
        decorator._computed("missing")
    assert decorator._reactive_state is None
    record = wrapped._reactive_state
    assert record is None or (record.decorators == [] and not record.pending_decorators)


def test_r3_8_registration_needs_a_vmx_identity() -> None:
    """R3.8: a decorator whose wrapped object is no VMx view-model cannot register."""

    class Foreign:
        name = "foreign"

    class Plain(ForwardingComponentVM[int]):
        @property
        def shown(self) -> int:
            return 1

    decorator = Plain(Foreign())  # type: ignore[arg-type]
    with pytest.raises(RuntimeError, match=r"Plain\(foreign\): the wrapped view-model is not"):
        decorator._computed("shown")


# ── R3.13 late registration ──────────────────────────────────────────────────


@pytest.mark.parametrize("failure", ["observer", "overflow"])
def test_r3_13_a_late_registration_whose_drain_fails_is_still_registered(
    failure: str, caplog: pytest.LogCaptureFixture
) -> None:
    """R3.13, R9.6, R16.10: the registration completes; the drain's failure is logged."""
    hub = MessageHub(development_diagnostics=True)

    class Late(ComponentVM):
        n: int

        def __init__(self) -> None:
            super().__init__(name="late", **services(hub))
            self.write = self._observable(n=0)
            self._computed("label")

        @property
        def label(self) -> str:
            return f"{self.n}:{getattr(self, 'extra', None)}"

    vm = Late()

    def on_name(name: str) -> None:
        if name != "label":
            return
        if failure == "observer":
            raise RuntimeError("observer failed")
        vm.write(n=vm.n + 1)

    subscription = vm.property_changed.subscribe(on_name)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive.graph"):
        set_extra = vm._observable(extra=1)
    subscription.dispose()
    expected = RuntimeError if failure == "observer" else ReactiveOverflowError
    errors = [record.exc_info[1] for record in caplog.records if record.exc_info]
    assert len(errors) == 1 and type(errors[0]) is expected
    assert "The late state registration of Late(late) failed" in caplog.records[0].getMessage()
    assert vm.extra == 1  # type: ignore[attr-defined]
    set_extra(extra=2)
    assert vm.label.endswith(":2")


# ── R7.3, R16.10 drain rules ─────────────────────────────────────────────────


def test_r7_3_a_scope_body_error_takes_precedence_over_a_drain_overflow() -> None:
    """R7.3, R9.6: the body error is raised; the overflow of the next write is raised by it."""
    hub = MessageHub(development_diagnostics=True)
    vm = ComponentVM(name="runaway", **services(hub))
    n = vm._signal(0)

    def runaway() -> None:
        if n.value > 0:
            n.value = n.value + 1

    vm.construct()
    StubEffect(state_of(vm), runaway).start()
    with pytest.raises(ValueError, match="body"), vm._change():
        n.value = 1
        raise ValueError("body")
    with pytest.raises(ReactiveOverflowError, match=r"Runaway|ComponentVM\(runaway\):effect"):
        n.value = 1_000_000


def test_r16_10_failing_hub_and_local_observers_do_not_stop_the_drain(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.10: both announcements reach every channel; the write raises the local failure."""
    hub = MessageHub()

    class Pair(ComponentVM):
        a: int

        def __init__(self) -> None:
            super().__init__(name="pair", **services(hub))
            self.write = self._observable(a=0)
            self._computed("b")

        @property
        def b(self) -> int:
            return self.a + 1

    vm = Pair()
    events: list[str] = []

    def failing_hub_observer(_message: object) -> None:
        raise RuntimeError("hub observer failed")

    def failing_local_observer(_name: str) -> None:
        raise RuntimeError("local observer failed")

    hub.messages.subscribe(failing_hub_observer)
    names = hub_names(hub)
    vm.property_changed.subscribe(lambda name: events.append(f"local:{name}"))
    vm.property_changed.subscribe(failing_local_observer)
    with caplog.at_level(logging.ERROR), pytest.raises(RuntimeError, match="local observer"):
        vm.write(a=1)
    assert names == ["pair.a", "pair.b"]
    assert events == ["local:a", "local:b"]
    assert vm.b == 2
    assert any("hub observer failed" in str(record.exc_info) for record in caplog.records)


# ── Labels and library names (R3.3, R9.6) ────────────────────────────────────


def test_r3_3_a_usage_error_names_the_class_of_the_instance() -> None:
    """R3.3, R9.6: ``Class(name)`` of the runtime class, whichever class registered."""

    class Base(ComponentVM):
        def __init__(self, name: str) -> None:
            super().__init__(name=name, **services())
            self._observable(x=1)

    class Sub(Base):
        def __init__(self) -> None:
            super().__init__("sub")
            self._observable(x=2)

    with pytest.raises(RuntimeError, match=r"^Sub\(sub\): 'x' is already registered$"):
        Sub()


def test_r3_3_the_library_names_are_computed_once_per_class_and_never_by_construct() -> None:
    """R3.3: the names of each ``vmx.`` class of the MRO, cached per class; no per-VM cost."""

    class Plain(ComponentVM):
        @property
        def shown(self) -> int:
            return 1

    vm = Plain(name="plain", **services())
    vm.construct()
    activate(vm)
    assert Plain not in _library_names_cache
    vm._computed("shown")
    names = _library_names(Plain)
    assert _library_names(Plain) is names
    assert {"name", "hint", "status", "is_constructed", "property_changed", "construct"} <= names
    assert "shown" not in names
    container_names = _library_names(CompositeVM)
    assert {"count", "current", "snapshot"} <= container_names
    assert "count" not in names


@pytest.mark.parametrize("kind", ["ComponentVMOf", "ReadonlyComponentVMOf"])
def test_r3_7_the_modeled_bases_register_state_and_computeds(kind: str) -> None:
    """R3.1, R3.2: subclasses of ``ComponentVMOf`` and ``ReadonlyComponentVMOf`` register."""
    hub = MessageHub()
    base: Any = ComponentVMOf if kind == "ComponentVMOf" else ReadonlyComponentVMOf

    class Modeled(base):
        filter: str

        def __init__(self) -> None:
            super().__init__(name="modeled", model=[1, 2, 3], **services(hub))
            self.write = self._observable(filter="odd")
            self._computed("shown")

        @property
        def shown(self) -> list[int]:
            return [item for item in self.model if (item % 2 == 1) == (self.filter == "odd")]

    vm = Modeled()
    vm.construct()
    names = hub_names(hub)
    assert vm.shown == [1, 3]
    vm.write(filter="even")
    assert vm.shown == [2]
    assert names == ["modeled.filter", "modeled.shown"]
    with pytest.raises(RuntimeError, match="'model' is a member of a VMx library class"):
        vm._observable(model=1)


# ── R19.11, R19.13 the development switch follows the hub ────────────────────


@pytest.fixture
def no_override() -> Any:
    """R19.13: a test that sets the override resets it (the reactive conftest also does)."""
    set_development_diagnostics(None)
    yield
    set_development_diagnostics(None)


@pytest.mark.parametrize("switch", [False, True])
def test_r19_11_a_vm_reports_its_message_hubs_switch(switch: bool, no_override: None) -> None:
    """R19.11 (option 1 of the owner decision, follow the hub): the hub's own switch."""
    vm = ComponentVM(
        name="vm",
        hub=MessageHub(development_diagnostics=switch),
        dispatcher=RxDispatcher.immediate(),
    )
    vm._signal(0)
    owner = state_of(vm)
    assert owner.development_diagnostics is switch
    assert development_diagnostics_for(owner) is switch
    decorator = Doubling(_wrapped(MessageHub(development_diagnostics=switch)), Source(MessageHub()))
    assert state_of(decorator).development_diagnostics is switch


def test_r19_11_any_other_hub_takes_the_dev_mode_flag(no_override: None) -> None:
    """R19.11: a hub that is no ``MessageHub`` takes ``sys.flags.dev_mode``."""
    vm = ComponentVM(name="vm", hub=NullMessageHub(), dispatcher=RxDispatcher.immediate())
    vm._signal(0)
    assert state_of(vm).development_diagnostics is bool(sys.flags.dev_mode)


def test_r19_13_the_override_wins_over_the_hub(no_override: None) -> None:
    """R19.13: ``set_development_diagnostics(True)`` wins over a hub that is off, and back."""
    vm = ComponentVM(
        name="vm",
        hub=MessageHub(development_diagnostics=False),
        dispatcher=RxDispatcher.immediate(),
    )
    vm._signal(0)
    owner = state_of(vm)
    set_development_diagnostics(True)
    assert development_diagnostics_for(owner) is True
    set_development_diagnostics(None)
    assert development_diagnostics_for(owner) is False
