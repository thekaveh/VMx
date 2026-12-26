"""The reaction kinds (phase 6, R12): ``_effect``, ``_reaction`` and ``_while_constructed``.

Their registration timing, their runs, their failures and the start as a drain
entry. The registration scopes and handles are in ``test_fix_r2_reactions.py``,
the lifecycle sequences in ``test_sequences.py`` and ``test_attack_lifecycle.py``.
Ports ``reactions.test.ts`` of the prototype.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.member_support import HookError, take
from tests.unit.reactive.native_support import Trigger, on_trigger, probe
from tests.unit.reactive.reaction_support import Host, stream_fed
from tests.unit.reactive.support import thrown_by
from tests.unit.reactive.vm_support import hub_names, state_of
from vmx._reactive.activation import activate
from vmx._reactive.development import set_development_diagnostics
from vmx._reactive.errors import ReactiveOverflowError, ReactiveWriteError
from vmx._reactive.graph import _graph
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.message_hub import MessageHub

pytestmark = pytest.mark.usefixtures("native_tracking")


# ── The reaction scope and the registration timing (R12.1, R12.2) ────────────


def test_start_timing_a_reaction_registered_before_construct_starts_at_construct() -> None:
    """R12.1, R12.2, R13.1 step 5."""
    vm = Host()
    vm.track("e", lambda: f"{vm.n}@{vm.state}")
    vm.set(n=1)
    assert vm.log == []
    vm.construct()
    assert vm.log == ["host.construct", "e+1@CONSTRUCTING"]


def test_registration_while_constructed_starts_at_once_and_while_destructed_later() -> None:
    """R12.2."""
    vm = Host()
    vm.construct()
    take(vm.log)
    vm.track("now", lambda: vm.n)
    assert take(vm.log) == ["now+0"]
    vm.destruct()
    take(vm.log)
    vm.track("later", lambda: vm.n)
    assert vm.log == []
    vm.construct()
    assert take(vm.log) == ["host.construct", "now+0", "later+0"]
    vm.dispose()
    take(vm.log)
    handle = vm.track("never", lambda: vm.n)
    assert state_of(vm).reactions == []
    handle()
    assert vm.log == []


def test_registration_inside_a_computed_raises_and_installs_nothing() -> None:
    """R5.7, R16.7: also a handle call (R12.10)."""
    vm = Host()
    handle = vm._effect(lambda: None)
    before = list(state_of(vm).reactions)
    calls: list[Callable[[], object]] = [
        lambda: vm._effect(lambda: None),
        lambda: vm._reaction(lambda: 0, lambda _value, _previous: None),
        lambda: vm._while_constructed(lambda: None),
        handle,
    ]
    for call in calls:
        reader = probe(MessageHub(), call)
        assert isinstance(thrown_by(lambda reader=reader: reader.value), ReactiveWriteError)  # type: ignore[misc]
    assert state_of(vm).reactions == before


def test_registration_with_native_tracking_off_installs_nothing(native_tracking_off: None) -> None:
    """Proposal §7.1, as in Swift and Rust."""
    vm = Host()
    handle = vm.track("e", lambda: vm.n)
    vm.construct()
    vm.set(n=1)
    handle()
    assert vm.log == ["host.construct"]


# ── Effects (R12.3) ──────────────────────────────────────────────────────────


def test_effect_cleanup_runs_before_each_run_and_at_the_stop() -> None:
    """R12.3: the effect may write."""
    vm = Host()
    mirror = vm._signal(0)

    def run() -> Callable[[], None]:
        n = vm.n
        vm.log.append(f"run:{n}")
        mirror.value = n * 10
        return lambda: vm.log.append(f"cleanup:{n}")

    vm._effect(run)
    vm.construct()
    vm.set(n=1)
    assert mirror.peek() == 10
    vm.destruct()
    vm.set(n=2)
    assert take(vm.log) == [
        *("host.construct", "run:0", "cleanup:0", "run:1"),
        *("cleanup:1", "host.destruct"),
    ]
    vm.construct()
    assert vm.log == ["host.construct", "run:2"]
    assert mirror.peek() == 20


def test_effect_cleanup_a_value_that_is_no_cleanup_is_ignored() -> None:
    """R12.3: ``lambda: vm.n`` is an effect without a cleanup."""
    vm = Host()
    runs: list[int] = []

    def run() -> Any:
        runs.append(vm.n)
        return 7

    vm._effect(run)
    vm.construct()
    vm.set(n=1)
    vm.destruct()
    assert runs == [0, 1]


def test_a_failing_re_run_is_reported_and_the_effect_stays_active(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.5: with the reads it made before the failure."""
    vm = Host()

    def run() -> None:
        if vm.n == 1:
            raise HookError("one")
        vm.log.append(f"run:{vm.n}")

    vm._effect(run)
    vm.construct()
    vm.set(n=1)
    assert stream_fed(caplog) == ["one"]
    vm.set(n=2)
    assert vm.log == ["host.construct", "run:0", "run:2"]


# ── The awaitable refusal (R12.3) ────────────────────────────────────────────


async def _coroutine_function(*_args: object) -> None:
    raise AssertionError("it never runs")


def test_coroutine_effect_fails_its_start_and_is_closed() -> None:
    """R12.3, R16.6: the base closes the coroutine, so nothing warns that it was not awaited."""
    vm = Host()
    vm._effect(_coroutine_function)  # type: ignore[arg-type]
    with pytest.raises(RuntimeError, match="awaitable"):
        vm.construct()
    assert vm.status is ConstructionStatus.DESTRUCTED


def test_coroutine_handler_is_reported_and_an_immediate_one_fails_the_start(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R12.3, R16.5, R16.6."""
    vm = Host()
    vm._reaction(lambda: vm.n, _coroutine_function)  # type: ignore[arg-type]
    vm.construct()
    vm.set(n=1)
    assert len(errors := stream_fed(caplog)) == 1
    assert "awaitable" in errors[0]
    with pytest.raises(RuntimeError, match="awaitable"):
        vm._reaction(lambda: vm.n, _coroutine_function, immediate=True)  # type: ignore[arg-type]


# ── Reactions (R12.4, R12.11) ────────────────────────────────────────────────


def _deliveries(vm: Host, select: Callable[[], Any], **options: Any) -> list[str]:
    seen: list[str] = []
    vm._reaction(select, lambda value, previous: seen.append(f"{previous}->{value}"), **options)
    return seen


def test_reaction_delivery_compares_with_equals_and_a_restart_takes_a_new_reference() -> None:
    """R12.4."""
    vm = Host()
    seen = _deliveries(vm, lambda: vm.n % 10)
    vm.construct()
    for n in (1, 11, 2):
        vm.set(n=n)
    vm.destruct()
    vm.set(n=3)
    vm.construct()
    vm.set(n=4)
    assert seen == ["0->1", "1->2", "3->4"]
    near = _deliveries(vm, lambda: vm.other, equals=lambda a, b: abs(a - b) < 5)
    for other in (3, 6, 8):
        vm.set(other=other)
    assert near == ["0->6"]


def test_reaction_delivery_with_immediate_and_previous() -> None:
    """R12.4: ``previous`` is the last value delivered before the stop."""
    vm = Host()
    seen = _deliveries(vm, lambda: vm.n, immediate=True)
    vm.construct()
    vm.set(n=5)
    vm.destruct()
    vm.set(n=7)
    vm.construct()
    assert seen == ["0->0", "0->5", "5->7"]


def test_reaction_delivery_of_an_immediate_start_waits_for_a_select_that_succeeds(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R12.4, R16.5."""
    vm = Host()

    def select() -> int:
        if vm.n == 0:
            raise HookError("select")
        return vm.n

    seen = _deliveries(vm, select, immediate=True)
    later = _deliveries(vm, select)
    vm.construct()
    assert stream_fed(caplog) == ["select", "select"]
    vm.set(n=1)
    vm.set(n=2)
    assert (take(seen), take(later)) == (["1->1", "1->2"], ["1->2"])
    # A restart forgets the old reference also when its select raises.
    vm.destruct()
    vm.set(n=0)
    vm.construct()
    vm.set(n=3)
    vm.set(n=4)
    assert (seen, later) == (["2->3", "3->4"], ["3->4"])


def test_a_failing_handler_runs_once_per_change(caplog: pytest.LogCaptureFixture) -> None:
    """R16.5: the reference is updated before the handler runs."""
    vm = Host()
    calls: list[int] = []

    def handler(value: int, _previous: int) -> None:
        calls.append(value)
        raise HookError(f"handler {value}")

    vm._reaction(lambda: vm.n + 0 * vm.other, handler)
    vm.construct()
    vm.set(n=1)
    vm.set(other=1)
    vm.set(n=2)
    assert calls == [1, 2]
    assert stream_fed(caplog) == ["handler 1", "handler 2"]


def test_a_reaction_handler_runs_untracked_and_may_write() -> None:
    """R12.4."""
    vm = Host()
    calls: list[int] = []

    def handler(value: int, _previous: int) -> None:
        calls.append(vm.other)
        vm.set(mode=f"m{value}")

    vm._reaction(lambda: vm.n, handler)
    vm.construct()
    vm.set(n=1)
    vm.set(other=9)
    assert (calls, vm.mode) == ([0], "m1")


def test_level_triggered_two_writes_during_a_drain_are_one_delivery_or_none() -> None:
    """R12.11 (RR3): the announcements stay lossless (R9.4)."""
    hub = MessageHub()
    vm = Host(hub)
    seen = _deliveries(vm, lambda: vm.n)
    vm.construct()
    vm.set(n=1)
    vm.set(n=0)
    assert take(seen) == ["0->1", "1->0"]
    trigger = Trigger(hub)

    def write_and_revert() -> None:
        vm.set(n=1)
        vm.set(n=0)

    on_trigger(hub, trigger, write_and_revert)
    names = hub_names(hub)
    trigger.set(go=True)
    assert (seen, names) == ([], ["trigger.go", "host.n", "host.n"])


# ── Alive reactions (R12.5) ──────────────────────────────────────────────────


def test_alive_reactions_run_from_the_activation_until_the_disposal_starts() -> None:
    """R4.1 step 4, R12.5: without an immediate run, and paused by no destruct."""
    vm = Host()
    seen: list[str] = []
    vm._reaction(
        lambda: vm.n,
        lambda value, _previous: seen.append(f"{value}@{vm.state}"),
        immediate=True,
        alive=True,
    )
    vm.set(n=1)
    assert seen == [], "not active before the activation"
    activate(vm)
    vm.set(n=2)
    vm.on["construct"] = lambda: vm.set(n=3)
    vm.construct()
    vm.on["destruct"] = lambda: vm.set(n=4)
    vm.destruct()
    vm.on["dispose"] = lambda: vm.set(n=5)
    vm.dispose()
    assert seen == ["2@DESTRUCTED", "3@CONSTRUCTING", "4@DESTRUCTING"]


def test_alive_reactions_registered_on_an_activated_view_model_start_at_once() -> None:
    """R12.2; and never belong to a construct (R12.10)."""
    vm = Host()
    seen: list[int] = []
    vm.on["construct"] = lambda: vm._reaction(
        lambda: vm.n, lambda value, _previous: seen.append(value), alive=True
    )
    vm.construct()
    vm.on.clear()
    vm.destruct()
    vm.set(n=1)
    assert seen == [1]


# ── Setups (R12.6) ───────────────────────────────────────────────────────────


class _Resource:
    def __init__(self, log: list[str]) -> None:
        self._log = log

    def dispose(self) -> None:
        self._log.append("disposed")


def test_while_constructed_runs_once_per_start_and_releases_its_resource() -> None:
    """R12.6: a setup records no dependency; the resource is a callable, a disposable or None."""
    vm = Host()
    vm.set_up("a")

    def setup() -> _Resource:
        vm.log.append(f"setup:{vm.n}")
        return _Resource(vm.log)

    vm._while_constructed(setup)
    vm._while_constructed(lambda: None)
    vm.construct()
    vm.set(n=1)
    vm.destruct()
    assert take(vm.log) == [
        *("host.construct", "a+", "setup:0"),
        *("disposed", "a-", "host.destruct"),
    ]
    vm.construct()
    assert vm.log == ["host.construct", "a+", "setup:1"]


def test_while_constructed_a_setup_that_ends_its_own_reaction_releases_at_once() -> None:
    """R12.6."""
    vm = Host()

    def setup() -> _Resource:
        vm.dispose()
        return _Resource(vm.log)

    vm._while_constructed(setup)
    vm.construct()
    assert vm.log == ["host.construct", "host.dispose", "disposed"]


# ── Starts as drain entries (R12.9, R12.12) ──────────────────────────────────


def test_start_drain_entry_the_writes_of_a_start_are_delivered_after_it() -> None:
    """R12.9: they settle at once, so the start reads them fresh."""
    hub = MessageHub()
    vm = Host(hub)
    vm.construct()
    take(vm.log)
    vm.property_changed.subscribe(lambda name: vm.log.append(f"announced:{name}"))

    def run() -> None:
        vm.set(other=vm.n + 1)
        vm.log.append(f"read:{vm.other}")

    vm._effect(run)
    assert vm.log == ["read:1", "announced:other"]


def test_start_drain_entry_inside_a_change_scope_the_scope_delivers() -> None:
    """R12.9, R7.1."""
    vm = Host()
    vm.construct()
    take(vm.log)
    vm.property_changed.subscribe(lambda name: vm.log.append(f"announced:{name}"))
    with vm._change():
        vm._effect(lambda: vm.set(other=1))
        vm.log.append("inside")
    assert vm.log == ["inside", "announced:other"]


def test_start_error_registration_raises_and_the_reaction_stays_active() -> None:
    """R12.12: with the reads it made, and with no pending run (R12.9)."""
    vm = Host()
    vm.construct()

    def run() -> None:
        n = vm.n
        vm.log.append(f"run:{n}")
        if n == 0:
            vm.set(n=1)
            raise HookError("first run")

    take(vm.log)
    with pytest.raises(HookError, match="first run"):
        vm._effect(run)
    assert take(vm.log) == ["run:0"]
    vm.set(n=2)
    assert vm.log == ["run:2"]


def test_start_error_registration_wins_over_the_error_of_the_drain() -> None:
    """R12.9, R16.10."""
    vm = Host()
    vm.construct()

    def fail(_name: str) -> None:
        raise ValueError("observer")

    vm.property_changed.subscribe(fail)

    def run() -> None:
        vm.set(n=vm.other + 1)
        if vm.other == 0:
            raise HookError("start")

    with pytest.raises(HookError):
        vm._effect(run)
    assert _graph.queue == []
    with pytest.raises(ValueError, match="observer"):
        vm._effect(lambda: vm.set(mode="b"))


def test_start_error_registration_of_a_start_whose_drain_overflows() -> None:
    """R9.6, R12.9, R19.11: the owner of the reaction is the bound owner."""
    set_development_diagnostics(True)
    vm = Host()
    vm.construct()
    with pytest.raises(ReactiveOverflowError, match=r"Host\(host\):effect#\d+ x"):
        vm._effect(lambda: vm.set(n=vm.n + 1))


# ── Failures and the lifecycle (R12.8, R13.1, R13.2) ─────────────────────────


def _failing_setup() -> None:
    raise HookError("setup")


def test_construct_start_failure_stops_the_started_reactions_in_reverse() -> None:
    """R13.1 step 5, R16.6, LIFE-014."""
    vm = Host()
    vm.set_up("a")
    vm.set_up("b")
    vm._while_constructed(_failing_setup)
    vm.set_up("c")
    with pytest.raises(HookError, match="setup"):
        vm.construct()
    assert vm.status is ConstructionStatus.DESTRUCTED
    assert vm.log == ["host.construct", "a+", "b+", "b-", "a-"]


def test_construct_start_failure_of_the_drain_bound() -> None:
    """R9.6, R13.1 step 5: the overflowing reaction stops too."""
    set_development_diagnostics(True)
    vm = Host()
    vm.set_up("a")

    def run() -> Callable[[], None]:
        vm.set(n=vm.n + 1)
        return lambda: None

    vm._effect(run)
    with pytest.raises(ReactiveOverflowError):
        vm.construct()
    assert vm.status is ConstructionStatus.DESTRUCTED
    assert vm.log[-1] == "a-"
    count = vm.n
    vm.set(n=count + 1)
    assert vm.n == count + 1, "the effect runs no more"


def test_a_first_run_that_raises_fails_the_construct_and_the_next_construct_runs_it() -> None:
    """R12.1, R16.6."""
    vm = Host()

    def run() -> None:
        if vm.n == 0:
            raise HookError("first run")

    vm._effect(run)
    with pytest.raises(HookError):
        vm.construct()
    assert vm.status is ConstructionStatus.DESTRUCTED
    vm.set(n=1)
    vm.construct()
    assert vm.status is ConstructionStatus.CONSTRUCTED


def test_r13_2_a_failing_on_destruct_resumes_the_reactions_once() -> None:
    """R13.2, LIFE-014."""
    vm = Host()

    def write_and_fail() -> None:
        vm.set(n=42)
        raise HookError("destruct")

    vm.on["destruct"] = write_and_fail
    vm.track("e", lambda: f"{vm.n}@{vm.state}")
    vm.construct()
    with pytest.raises(HookError):
        vm.destruct()
    assert vm.status is ConstructionStatus.CONSTRUCTED
    assert take(vm.log) == [
        *("host.construct", "e+0@CONSTRUCTING", "e-0@CONSTRUCTING"),
        *("host.destruct", "e+42@CONSTRUCTED"),
    ]
    vm.set(n=43)
    assert vm.log == ["e-42@CONSTRUCTED", "e+43@CONSTRUCTED"]


def test_r13_2_a_failing_member_restarts_the_reactions() -> None:
    """R13.2 step 4."""
    vm = Host()
    member = vm._member(Host, name="member", log=vm.log)
    member.fails.add("destruct")
    vm.set_up("s")
    vm.construct()
    take(vm.log)
    with pytest.raises(HookError, match="member"):
        vm.destruct()
    assert vm.status is ConstructionStatus.CONSTRUCTED
    assert vm.log == ["s-", "member.destruct", "s+"]


def test_teardown_failure_is_swallowed_and_every_other_cleanup_runs(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R12.7, R12.8, R16.12, DISP-009."""

    def fail() -> None:
        raise HookError("cleanup")

    for end in ("destruct", "dispose"):
        vm = Host()
        vm.set_up("a")
        vm._effect(lambda: fail)
        vm._while_constructed(lambda: fail)
        vm.set_up("b")
        vm._own(lambda: vm.log.append("owned"))  # noqa: B023
        vm.construct()
        take(vm.log)
        getattr(vm, end)()
        owned = ["owned"] if end == "dispose" else []
        assert vm.log == ["b-", "a-", f"host.{end}", *owned]
    assert stream_fed(caplog) == []
