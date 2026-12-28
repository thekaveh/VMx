"""Registration scopes and handles of reactions (phase 6, R12.10), and R13.2 after a rollback.

Ports the R12.10 and R13.2 blocks of ``fix-r2.test.ts``, and RR5 and LC7 of the
second attack round of the prototype.
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from tests.unit.reactive.member_support import HookError, take
from tests.unit.reactive.reaction_support import Host, stream_fed
from tests.unit.reactive.vm_support import node_of, services, state_of
from vmx.composites.composite_vm import CompositeVM
from vmx.lifecycle.status import ConstructionStatus

pytestmark = pytest.mark.usefixtures("native_tracking")


def test_r12_10_each_handle_removes_its_reaction_for_good() -> None:
    """R12.10: the cleanup or teardown runs once, and the handle is idempotent."""
    vm = Host()
    handles = [
        vm.track("e", lambda: vm.n),
        vm._reaction(lambda: vm.n, lambda value, _previous: vm.log.append(f"r:{value}")),
        vm.set_up("s"),
    ]
    vm.construct()
    vm.set(n=1)
    take(vm.log)
    for handle in handles * 2:
        handle()
    assert take(vm.log) == ["e-1", "s-"]
    assert (state_of(vm).reactions, node_of(vm, "n").observers) == ([], {})
    vm.set(n=2)
    vm.reconstruct()
    assert vm.log == ["host.destruct", "host.construct"]


def test_r12_10_a_reaction_that_a_run_registered_ends_with_that_run() -> None:
    """R12.10 (RR5): exactly one inner effect at any time."""
    vm = Host()

    def outer() -> None:
        mode = vm.mode
        vm.track(mode, lambda: vm.n)

    vm._effect(outer)
    vm.construct()
    vm.set(mode="b")
    vm.set(n=1)
    vm.destruct()
    vm.set(n=2)
    vm.construct()
    vm.set(n=3)
    assert vm.log == [
        *("host.construct", "a+0", "a-0", "b+0", "b-0", "b+1", "b-1", "host.destruct"),
        *("host.construct", "b+2", "b-2", "b+3"),
    ]


def test_r12_10_nested_reactions_end_the_deepest_and_the_last_first() -> None:
    """R12.7, R12.10."""
    vm = Host()

    def outer() -> Callable[[], None]:
        vm.set_up("x")

        def inner() -> Callable[[], None]:
            vm.set_up("deep")
            return lambda: vm.log.append("inner-")

        vm._effect(inner)
        return lambda: vm.log.append("outer-")

    handle = vm._effect(outer)
    vm.construct()
    take(vm.log)
    handle()
    assert vm.log == ["deep-", "inner-", "x-", "outer-"]


def test_r12_10_a_run_that_removes_its_own_reaction_runs_its_cleanup_at_once() -> None:
    """R12.3, R12.10: every cleanup runs exactly once."""
    vm = Host()

    def run() -> Callable[[], None]:
        n = vm.n
        if n == 1:
            handle()
        return lambda: vm.log.append(f"cleanup:{n}")

    handle = vm._effect(run)
    vm.construct()
    vm.set(n=1)
    vm.set(n=2)
    assert vm.log == ["host.construct", "cleanup:0", "cleanup:1"]


def test_r12_10_a_reaction_of_on_construct_survives_a_rollback_and_ends_with_its_construct() -> (
    None
):
    """R12.10 (LC7): one copy runs."""
    vm = Host()
    runs: list[int] = []
    vm.on["construct"] = lambda: vm._effect(lambda: runs.append(vm.n))
    vm.fails.add("destruct")
    vm.construct()
    with pytest.raises(HookError):
        vm.destruct()
    vm.set(n=1)
    assert runs == [0, 0, 1], "the rollback restarted the one effect"
    vm.fails.clear()
    vm.reconstruct()
    vm.reconstruct()
    vm.set(n=2)
    assert runs == [0, 0, 1, 1, 1, 2]
    vm.destruct()
    assert state_of(vm).reactions == []


def test_r12_10_a_construct_that_rolls_back_removes_the_reactions_it_registered() -> None:
    """R12.10, LIFE-014."""
    vm = Host()

    def register_and_fail() -> None:
        vm.set_up("s")
        raise HookError("construct")

    vm.on["construct"] = register_and_fail
    vm.track("e", lambda: vm.n)
    with pytest.raises(HookError):
        vm.construct()
    assert [reaction.kind for reaction in state_of(vm).reactions] == ["effect"]
    vm.on.clear()
    vm.construct()
    assert vm.log == ["host.construct", "host.construct", "e+0"]


@pytest.mark.parametrize("auto_construct", [False, True], ids=["plain", "commit_step"])
def test_r12_10_a_registration_after_the_base_hook_of_a_container_belongs_to_the_construct(
    auto_construct: bool,
) -> None:
    """R12.10: also after a commit step, which wrote Constructed already (spec/06 §5.1)."""

    class Shelf(CompositeVM[Host]):
        def _on_construct(self) -> None:
            super()._on_construct()
            self._while_constructed(lambda: None)

    shelf = Shelf(name="shelf", auto_construct_on_add=auto_construct, **services())
    for _construct in range(2):
        shelf.construct()
        assert [reaction.scope for reaction in state_of(shelf).reactions] == ["construct"]
        shelf.destruct()
        assert state_of(shelf).reactions == []


def test_r13_2_a_setup_that_the_destruct_tore_down_runs_again_after_the_rollback() -> None:
    """R13.2."""
    vm = Host()
    vm.fails.add("destruct")
    vm.set_up("s")
    vm.construct()
    take(vm.log)
    with pytest.raises(HookError):
        vm.destruct()
    assert vm.log == ["s-", "host.destruct", "s+"]
    assert vm.status is ConstructionStatus.CONSTRUCTED


def test_r13_2_a_reaction_registered_during_the_failed_destruct_starts_at_the_rollback() -> None:
    """R12.2, R13.2: in index order; a restart that fails is logged and changes nothing."""
    vm = Host()

    def register_and_fail() -> None:
        vm.track("new", lambda: vm.state)
        raise HookError("destruct")

    vm.on["destruct"] = register_and_fail
    vm.track("old", lambda: vm.state)
    vm.construct()
    take(vm.log)
    with pytest.raises(HookError, match="destruct"):
        vm.destruct()
    assert vm.log == [
        *("old-CONSTRUCTING", "host.destruct"),
        *("old+CONSTRUCTED", "new+CONSTRUCTED"),
    ]


def test_r13_2_a_restart_that_fails_is_logged(caplog: pytest.LogCaptureFixture) -> None:
    """R13.2: the outcome of the destruct does not change."""
    vm = Host()
    starts: list[str] = []

    def setup() -> None:
        starts.append(vm.state)
        if len(starts) == 2:
            raise HookError("restart")

    vm._while_constructed(setup)
    vm.set_up("after")
    vm.fails.add("destruct")
    vm.construct()
    with pytest.raises(HookError, match="host"):
        vm.destruct()
    assert stream_fed(caplog) == ["restart"]
    assert (starts, vm.log[-1]) == (["CONSTRUCTING", "CONSTRUCTED"], "after+")
