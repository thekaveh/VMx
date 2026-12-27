"""Members, reactions and registrations during lifecycle transitions (phase 6, R11 to R13).

Ports ``attack-r1-lifecycle.test.ts`` and ``attack-r2-lifecycle.test.ts``. L2, T2,
LC5 to LC7 are in ``test_sequences.py``, ``test_fix_r2_reactions.py`` and
``test_reactions.py``.
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from tests.unit.reactive.member_support import take
from tests.unit.reactive.reaction_support import Host, stream_fed
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.lifecycle.status import ConstructionStatus

pytestmark = pytest.mark.usefixtures("native_tracking")

CONSTRUCTED = ConstructionStatus.CONSTRUCTED
DESTRUCTED = ConstructionStatus.DESTRUCTED


# ── Registration during a transition (R11.4, R12.2) ──────────────────────────


@pytest.mark.parametrize("where", ["effect", "setup", "hook"])
def test_a_member_registered_during_a_construct_is_constructed_with_it(where: str) -> None:
    """R11.4 (L1a to L1d)."""
    vm = Host()

    def register() -> None:
        if not vm._registered_members():
            vm._member(Host, name="late", log=vm.log)

    if where == "effect":
        vm._effect(register)
    elif where == "setup":
        vm._while_constructed(register)
    else:
        vm.on["construct"] = register
    vm.construct()
    assert vm._registered_members()[0].status is CONSTRUCTED
    assert vm.log == ["host.construct", "late.construct"]


# ── Library calls inside an effect add no dependency (R5.7) ──────────────────


def test_an_effect_that_disposes_a_view_model_it_read_runs_once_per_cause() -> None:
    """R5.7 (T1a)."""
    vm = Host()
    item = Host(name="item")

    def run() -> None:
        vm.log.append(f"run:{item.n}")
        if item.n:
            item.dispose()

    vm._effect(run)
    vm.construct()
    item.set(n=1)
    assert vm.log == ["host.construct", "run:0", "run:1"]


def test_an_effect_that_constructs_a_view_model_does_not_follow_its_status(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R5.7 (T1b, T1c)."""
    vm = Host()
    child = Host(name="child")
    child._member(Host, name="leaf", log=[])

    def run() -> None:
        vm.log.append(f"run:{vm.mode}")
        child.construct()
        vm._member(Host, name="late", log=[])

    vm._effect(run)
    vm.construct()
    child.destruct()
    assert vm.log == ["host.construct", "run:a"]
    assert (child.status, stream_fed(caplog)) == (DESTRUCTED, [])


def test_an_effect_that_adds_a_child_does_not_follow_the_childs_status() -> None:
    """R5.7, R15.1 (T1d): ``len()`` is a native node here, so the add itself is one more cause."""
    vm = Host()
    rows: CompositeVM[Host] = CompositeVM(name="rows", hub=vm._hub, dispatcher=vm._dispatcher)

    def run() -> None:
        vm.log.append(f"run:{len(rows)}")
        if vm.n and len(rows) == 0:
            rows.add(Host(name="row"))

    vm._effect(run)
    vm.construct()
    vm.set(n=1)
    assert take(vm.log) == ["host.construct", "run:0", "run:0", "run:1"]
    rows.construct()
    assert vm.log == []


# ── The order of members and reactions (R13.1 to R13.3) ──────────────────────


def test_a_member_sees_the_resources_of_its_owner_while_it_destructs() -> None:
    """R13.2 steps 4 and 5 (L3)."""
    vm = Host()
    connection = {"open": False}
    vm.on["construct"] = lambda: connection.update(open=True)
    vm.on["destruct"] = lambda: connection.update(open=False)
    vm._member(Host, name="first", log=vm.log)
    second = vm._member(Host, name="second", log=vm.log)
    found: list[bool] = []
    second.on["destruct"] = lambda: found.append(connection["open"])
    vm.construct()
    take(vm.log)
    vm.destruct()
    assert vm.log == ["second.destruct", "first.destruct", "host.destruct"]
    assert found == [True]


def test_a_member_that_changed_on_its_own_is_brought_along() -> None:
    """R13.1 step 4, R13.2 step 4 (L4, L5)."""
    vm = Host()
    member = vm._member(Host, name="m", log=vm.log)
    member.construct()
    vm.construct()
    assert take(vm.log) == ["m.construct", "host.construct"]
    member.destruct()
    vm.destruct()
    assert take(vm.log) == ["m.destruct", "host.destruct"]
    vm.construct()
    assert member.status is CONSTRUCTED


def test_a_dispose_runs_no_on_destruct_and_tears_the_reactions_down() -> None:
    """R13.3 (L6)."""
    vm = Host()
    vm._member(Host, name="m", log=vm.log)
    vm.set_up("s")
    vm.construct()
    take(vm.log)
    vm.dispose()
    assert vm.log == ["s-", "m.dispose", "host.dispose"]


def test_a_nested_construct_starts_each_members_reactions_with_it() -> None:
    """R13.1 (L7)."""
    vm = Host()
    for name in ("a", "b"):
        vm._member(Host, name=name, log=vm.log).set_up(name)
    vm.set_up("owner")
    vm.construct()
    assert vm.log == ["host.construct", "a.construct", "a+", "b.construct", "b+", "owner+"]


@pytest.mark.parametrize("kind", ["effect", "setup"])
@pytest.mark.parametrize("end", ["destruct", "dispose"])
def test_a_cleanup_runs_while_the_member_it_used_is_constructed(kind: str, end: str) -> None:
    """R13.2 step 3, R13.3 step 2 (LC1 to LC3)."""
    vm = Host()
    member = vm._member(Host, name="m", log=vm.log)

    def start() -> Callable[[], None]:
        vm.log.append(f"start:{member.state}")
        return lambda: vm.log.append(f"end:{member.state}")

    (vm._effect if kind == "effect" else vm._while_constructed)(start)
    vm.construct()
    assert take(vm.log) == ["host.construct", "m.construct", "start:CONSTRUCTED"]
    getattr(vm, end)()
    assert vm.log == ["end:CONSTRUCTED", f"m.{end}", f"host.{end}"]


def test_a_member_registered_by_a_members_on_destruct_waits_for_the_next_construct() -> None:
    """R11.4 (LC4)."""
    vm = Host()
    first = vm._member(Host, name="first", log=vm.log)
    late: list[ComponentVM] = []

    def register() -> None:
        if not late:
            late.append(vm._member(Host, name="late", log=vm.log))

    first.on["destruct"] = register
    vm.construct()
    vm.destruct()
    assert late[0].status is DESTRUCTED
    vm.construct()
    assert late[0].status is CONSTRUCTED
