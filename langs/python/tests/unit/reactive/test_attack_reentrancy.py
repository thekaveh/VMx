"""Re-entrant writes of reactions, handlers and observers (phase 6, R9.2, R9.3, R12.9).

A reaction is never entered again by its own write: a run completes before the
next one starts, and each cleanup runs once. Ports R1a to R7 of
``attack-r1-reentrancy.test.ts`` and RR1, RR2 and RR4 of
``attack-r2-reentrancy.test.ts``. RR3 is the level-triggered case of
``test_reactions.py`` and RR5 the nested case of ``test_fix_r2_reactions.py``.
"""

from __future__ import annotations

import inspect
from collections import Counter
from collections.abc import Callable

import pytest

from tests.unit.reactive.command_support import Raises
from tests.unit.reactive.member_support import take
from tests.unit.reactive.native_support import Trigger, on_trigger, probe
from tests.unit.reactive.reaction_support import Host
from tests.unit.reactive.vm_support import hub_names, services
from vmx._reactive.activation import activate
from vmx._reactive.registration import StateWriter
from vmx.components.component_vm import ComponentVM
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub

pytestmark = pytest.mark.usefixtures("native_tracking", "tracked_predicates")


def _normalize(vm: Host) -> Callable[[], None]:
    """An effect that sets ``mode`` on its first run and otherwise reads ``other``."""

    def run() -> None:
        mode = vm.mode
        vm.log.append(f"enter:{mode}")
        if mode == "a":
            vm.set(mode="b")
        else:
            vm.log.append(f"other:{vm.other}")
        vm.log.append(f"exit:{mode}")

    return run


SEQUENTIAL = ["enter:a", "exit:a", "enter:b", "other:0", "exit:b"]


@pytest.mark.parametrize("while_constructed", [False, True], ids=["R1a", "R1b"])
def test_a_first_run_completes_before_the_run_it_caused(while_constructed: bool) -> None:
    """R12.9 (R1a, R1b), and the last run decides the dependencies (R2, R5.2)."""
    vm = Host()
    if while_constructed:
        vm.construct()
        vm._effect(_normalize(vm))
    else:
        vm._effect(_normalize(vm))
        vm.construct()
    assert take(vm.log) == ["host.construct", *SEQUENTIAL]
    vm.set(other=1)
    assert vm.log == ["enter:b", "other:1", "exit:b"]


def test_every_cleanup_that_a_run_returned_runs_once() -> None:
    """R12.3 (R3)."""
    vm = Host()

    def read() -> int:
        n = vm.n
        if n == 0:
            vm.set(n=1)
        return n

    vm.track("e", read)
    vm.construct()
    vm.destruct()
    assert vm.log == ["host.construct", "e+0", "e-0", "e+1", "e-1", "host.destruct"]


def test_an_immediate_handler_is_not_entered_again_by_its_own_write() -> None:
    """R12.4, R12.9 (R4)."""
    vm = Host()

    def handler(value: int, _previous: int) -> None:
        vm.log.append(f"enter:{value}")
        if value == 0:
            vm.set(n=1)
        vm.log.append(f"exit:{value}")

    vm._reaction(lambda: vm.n, handler, immediate=True)
    vm.construct()
    assert vm.log == ["host.construct", "enter:0", "exit:0", "enter:1", "exit:1"]


class Doubler(ComponentVM):
    a: int

    def __init__(self, hub: MessageHub, name: str = "doubler") -> None:
        super().__init__(name=name, **services(hub))
        self.set: StateWriter = self._observable(a=0)
        self._computed("double")

    @property
    def double(self) -> int:
        return self.a * 2


def test_a_hub_observer_that_writes_during_a_delivery_loses_nothing() -> None:
    """R9.3, R9.4 (R5): FIFO, and every observer reads the current state."""
    hub = MessageHub()
    vm = Doubler(hub)
    activate(vm)
    seen: list[str] = []

    def write_once(message: object) -> None:
        if isinstance(message, PropertyChangedMessage) and vm.a == 1:
            vm.set(a=2)

    def record(message: object) -> None:
        if isinstance(message, PropertyChangedMessage):
            seen.append(f"{message.property_name}={vm.a}/{vm.double}")

    hub.messages.subscribe(write_once)
    hub.messages.subscribe(record)
    vm.set(a=1)
    assert seen == ["a=2/4", "double=2/4"] * 2


def test_an_effect_that_writes_and_reads_the_fresh_value_runs_once_per_cause() -> None:
    """R6.7, R9.2 (R6a, R6b): its announcements follow the run."""
    hub = MessageHub()
    source = Host(hub, "source")
    vm = Doubler(hub)
    events: list[str] = []

    def mirror() -> None:
        vm.set(a=source.n)
        events.append(f"effect:{vm.double}")

    vm._effect(mirror)
    vm.construct()
    hub.messages.subscribe(
        lambda message: (
            events.append(message.property_name)
            if isinstance(message, PropertyChangedMessage)
            else None
        )
    )
    events.clear()
    source.set(n=3)
    assert events == ["n", "effect:6", "a", "double"]


def test_a_command_listener_that_writes_what_the_predicate_reads_converges_flat() -> None:
    """R9.3, R10.3 (R7): the delivery does not recurse on the call stack."""
    vm = Host()
    step = vm._relay_command(lambda: None, lambda: vm.n < 3)
    depths: list[int] = []

    def listener() -> None:
        depths.append(len(inspect.stack(0)))
        if step.can_execute():
            vm.set(n=vm.n + 1)

    raises = Raises(step, listener)
    step.can_execute()
    vm.set(n=1)
    assert (vm.n, raises.count, len(set(depths))) == (3, 3, 1)


def test_an_equality_that_writes_does_not_enter_the_settle_again() -> None:
    """R6.10 (RR1): each change is announced once."""
    hub = MessageHub()
    audit = Host(hub, "audit")

    class Rounded(ComponentVM):
        level: float

        def __init__(self) -> None:
            super().__init__(name="source", **services(hub))
            self.set: StateWriter = self._observable(level=1.0)

            def counting(a: int, b: int) -> bool:
                audit.set(n=audit.n + 1)
                return a == b

            self._computed(rounded=counting)

        @property
        def rounded(self) -> int:
            return round(self.level)

    source = Rounded()
    activate(source)
    names = hub_names(hub)
    source.set(level=2.0)
    assert Counter(names) == {"source.level": 1, "source.rounded": 1}


def test_the_reads_of_an_equality_are_no_dependency_of_the_effect_that_writes() -> None:
    """R6.10 (RR2)."""
    settings = Host(name="settings")
    sensor = Host(name="sensor")

    class Display(ComponentVM):
        shown: int

        def __init__(self) -> None:
            super().__init__(name="display", **services())
            self.set: StateWriter = self._observable(
                {"shown": lambda a, b: abs(a - b) < settings.n}, shown=0
            )

    display = Display()
    runs: list[int] = []

    def show() -> None:
        runs.append(sensor.n)
        display.set(shown=sensor.n)

    display._effect(show)
    display.construct()
    settings.set(n=1)
    assert runs == [0]
    sensor.set(n=3)
    assert runs == [0, 3]


def test_a_hub_observer_reads_a_computed_fresh_after_its_own_write() -> None:
    """R3.9, R9.3 (RR4)."""
    hub = MessageHub()
    source = Host(hub, "source")
    view = probe(hub, lambda: f"n={source.n}", "view")
    trigger = Trigger(hub)
    reads: list[str] = []

    def write_then_read() -> None:
        source.set(n=5)
        reads.append(view.value)

    on_trigger(hub, trigger, write_then_read)
    trigger.set(go=True)
    assert reads == ["n=5"]
