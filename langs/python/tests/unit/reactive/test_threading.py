"""Threads and the reactive drain (R18, R13.4, R19.12).

One thread holds the drain. The tests order their threads with recorded waits
(``wait_until_waiting``) and events, never with sleeps, and bound every wait with
``HANG_GUARD``. A *cycle* is the case of the refused wait: the drainer delivers to
an observer that sends to a hub whose batch the other thread holds.
"""

from __future__ import annotations

import asyncio
import threading
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from functools import partial
from typing import Any

import pytest

from tests.liveness import join_thread, wait_event
from tests.unit.reactive.conftest import Reports
from tests.unit.reactive.member_support import Leaf, Shelf
from tests.unit.reactive.native_support import messages
from tests.unit.reactive.reaction_support import Host
from tests.unit.reactive.vm_support import node_of, services, state_of
from tests.wait_graph_seams import WaitRequests, wait_until_waiting
from vmx._reactive import gate, graph
from vmx._reactive.activation import activate
from vmx._reactive.development import set_development_diagnostics
from vmx._reactive.errors import ReactiveOverflowError
from vmx._reactive.reactions import SetupReaction
from vmx._reactive.registration import state_of as record_of
from vmx._wait_for_graph import WAITS
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub
from vmx.tree.walk import walk


class Sum(ComponentVM):
    """State ``a`` and the computed ``b = a + 1``, whose evaluations a test can watch."""

    a: int

    def __init__(self, hub: MessageHub | None = None, name: str = "sum") -> None:
        super().__init__(name=name, **services(hub))
        self.set = self._observable(a=0)
        self.evaluating: Callable[[int], None] = lambda _a: None
        self._computed("b")

    @property
    def b(self) -> int:
        a = self.a
        self.evaluating(a)
        return a + 1


class _Worker(threading.Thread):
    """A thread whose failure the test sees when it joins."""

    def __init__(self, run: Callable[[], object]) -> None:
        super().__init__(daemon=True)
        self._body = run
        self.failure: BaseException | None = None
        self.start()

    def run(self) -> None:
        try:
            self._body()
        except BaseException as error:
            self.failure = error

    def finish(self) -> None:
        join_thread(self)
        if self.failure is not None:
            raise self.failure


@contextmanager
def _held(scope: Callable[[], Any]) -> Iterator[_Worker]:
    """Another thread is inside ``with scope():`` while the body runs."""
    entered, leave = threading.Event(), threading.Event()

    def run() -> None:
        with scope():
            entered.set()
            assert wait_event(leave)

    worker = _Worker(run)
    try:
        assert wait_event(entered)
        yield worker
    finally:
        leave.set()
        worker.finish()


def _waits_then(worker: _Worker, assertion: Callable[[], None]) -> None:
    """*assertion* while *worker* has a recorded wait."""
    assert worker.ident is not None
    wait_until_waiting(worker.ident)
    assertion()


class Cycle:
    """The drainer delivers ``b`` to an observer that waits for a hub batch of this thread."""

    def __init__(self) -> None:
        self.hub = MessageHub()
        self.other = MessageHub()
        self.vm = Sum(self.hub)
        self.log = messages(self.hub, "sum", "late")
        activate(self.vm)
        self._sent = False

        def on_next(message: object) -> None:
            if getattr(message, "property_name", None) == "b" and not self._sent:
                self._sent = True
                self.other.send(PropertyChangedMessage.create(self, "cycle", "sent"))
                self.log.append("sent")

        self.hub.messages.subscribe(on_next)

    def run(self, inside: Callable[[], None]) -> None:
        """Run *inside* on this thread, whose waits for the drain are refused."""
        with self.other.batch():
            drainer = _Worker(lambda: self.vm.set(a=1))
            assert drainer.ident is not None
            wait_until_waiting(drainer.ident)
            inside()
        drainer.finish()


# ── Writes (R18.1, R18.2, R18.5) ─────────────────────────────────────────────


def test_r18_1_two_writers_lose_no_write_and_their_deliveries_do_not_overlap() -> None:
    """R18.1, R18.5."""
    vm = Sum()
    activate(vm)
    busy = threading.Lock()
    faults: list[str] = []

    def on_next(name: str) -> None:
        if not busy.acquire(blocking=False):
            faults.append("overlap")
            return
        try:
            if not gate.holds():
                faults.append("not the drainer")
        finally:
            busy.release()

    vm._property_changed_subject.subscribe(on_next)
    version = node_of(vm, "a").version

    def write(first: int) -> None:
        for value in range(first, first + 1000, 2):
            vm.set(a=value)

    workers = [_Worker(partial(write, first)) for first in (1, 2)]
    for worker in workers:
        worker.finish()
    assert (faults, node_of(vm, "a").version - version) == ([], 1000)
    assert vm.b == vm.a + 1
    assert node_of(vm, "b").value == vm.a + 1


def test_r18_1_a_write_waits_for_the_change_scope_of_another_thread() -> None:
    """R18.1: and then settles on its own."""
    hub = MessageHub()
    first, second = Sum(hub, "first"), Sum(hub, "second")
    log = messages(hub, "first", "second")
    activate(first)
    activate(second)
    with _held(first._change):
        worker = _Worker(lambda: second.set(a=1))
        _waits_then(worker, lambda: None)
        assert (log, second.a) == ([], 0)
    worker.finish()
    assert log == ["second.a", "second.b"]


def test_r18_1_the_announcements_of_a_scope_come_before_a_write_that_waited() -> None:
    """R18.1."""
    hub = MessageHub()
    vm = Sum(hub)
    log: list[tuple[str, int]] = []
    vm._property_changed_subject.subscribe(lambda name: log.append((name, getattr(vm, name))))
    activate(vm)
    wrote, waiting = threading.Event(), threading.Event()

    def scope() -> None:
        with vm._change():
            vm.set(a=1)
            wrote.set()
            assert wait_event(waiting)

    holder = _Worker(scope)
    assert wait_event(wrote)
    writer = _Worker(lambda: vm.set(a=5))
    _waits_then(writer, waiting.set)
    holder.finish()
    writer.finish()
    assert log == [("a", 1), ("b", 2), ("a", 5), ("b", 6)]


def test_r18_2_a_wait_that_closes_a_cycle_is_refused_and_the_write_commits() -> None:
    """R18.2: the second clause of the threading entry of the proposal."""
    cycle = Cycle()
    vm = cycle.vm
    seen: list[tuple[int, int]] = []

    def write() -> None:
        vm.set(a=10)
        seen.append((vm.a, vm.b))

    cycle.run(write)
    assert seen == [(10, 11)]
    assert cycle.log == ["sum.a", "sum.b", "sent", "sum.a", "sum.b"]
    assert (vm.b, node_of(vm, "b").value) == (11, 11)


def test_r18_2_a_refused_scope_commits_each_write_and_leaves_one_request() -> None:
    """R18.2, Decision rule 2: the announcements come in the order of a settle."""
    cycle = Cycle()
    late = Sum(cycle.hub, "late")
    activate(late)
    queued: list[int] = []

    def scope() -> None:
        with cycle.vm._change():
            with cycle.vm._change():
                late.set(a=1)
            late.set(a=2)
            assert (late.a, late.b) == (2, 3)
            queued.append(len(graph._graph.queue) - graph._graph.head)
            cycle.vm.set(a=7)
            cycle.vm._invalidate("b")
        queued.append(len(graph._graph.queue) - graph._graph.head)

    cycle.run(scope)
    assert queued == [0, 1]
    assert cycle.log == ["sum.a", "sum.b", "sent", "sum.a", "late.a", "sum.b", "late.b"]


def test_r18_2_a_refused_write_during_the_evaluation_of_its_dependent_is_not_lost() -> None:
    """R18.2: the evaluation that read the old value leaves the node dirty."""
    vm = Sum()
    activate(vm)
    hub = MessageHub()
    log: list[int] = []
    vm._property_changed_subject.subscribe(lambda name: log.append(vm.b) if name == "b" else None)

    def evaluating(a: int) -> None:
        if a == 1:
            hub.send(PropertyChangedMessage.create(vm, "vm", "waits"))

    vm.evaluating = evaluating
    with hub.batch():
        drainer = _Worker(lambda: vm.set(a=1))
        _waits_then(drainer, lambda: vm.set(a=2))
    drainer.finish()
    assert (node_of(vm, "b").value, vm.b, log[-1]) == (3, 3, 3)


def test_r18_2_the_baselines_of_a_refused_activation_reach_the_drainer() -> None:
    """R12.9, R4.1: an activation takes its baselines on the drainer."""
    cycle = Cycle()
    late = Sum(cycle.hub, "late")
    memo = late._memo(lambda _previous: cycle.vm.b)

    def inside() -> None:
        activate(late)
        assert not node_of(late, "b").evaluated
        assert late.b == 1
        assert memo.value == 2
        assert not memo._node.evaluated

    cycle.run(inside)
    assert (node_of(late, "b").evaluated, node_of(late, "b").value) == (True, 1)
    late.set(a=1)
    assert cycle.log[-2:] == ["late.a", "late.b"]


def test_r18_2_a_reader_that_holds_the_drain_runs_the_request_at_its_end() -> None:
    """R18.2, R18.7: with a state of its own, although the read is part of an evaluation."""
    hub, other = MessageHub(), Host(name="other")
    vm, waits = Sum(hub), MessageHub()
    log = messages(hub, "sum")
    activate(vm)

    def on_next(message: object) -> None:
        if getattr(message, "property_name", None) == "b":
            other.set(n=vm.b)

    hub.messages.subscribe(on_next)

    def slow(_previous: object) -> int:
        waits.send(PropertyChangedMessage.create(vm, "vm", "waits"))
        return other.n

    memo = other._memo(slow)
    with waits.batch():
        reader = _Worker(lambda: graph.as_evaluation(lambda: memo.value))
        _waits_then(reader, lambda: vm.set(a=1))
        assert log == []
    reader.finish()
    assert (log, other.n) == (["sum.a", "sum.b"], 2)


def test_r18_2_the_overflow_of_a_drain_keeps_the_request_of_another_thread(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """R9.6, R18.2: nobody would repeat it."""
    set_development_diagnostics(True)
    monkeypatch.setattr(graph, "DRAIN_LIMIT", 5)
    vm = Sum()
    sent: list[int] = []

    def on_name(name: str) -> None:
        vm.set(a=vm.a + 1)
        if vm.a == 6:
            graph.send_later("a send", lambda: sent.append(vm.a))

    vm._property_changed_subject.subscribe(on_name)
    with pytest.raises(ReactiveOverflowError):
        vm.set(a=1)
    assert sent == [6]


# ── Reads (R18.3, R18.4) ─────────────────────────────────────────────────────


def test_r18_4_a_read_while_another_thread_holds_the_drain_stores_nothing() -> None:
    """R18.4: the frame around the read still records it."""
    vm = Sum()
    calls: list[int] = []

    def double(_previous: object) -> int:
        calls.append(1)
        return 2 * vm.a

    memo = vm._memo(double)
    outer = vm._memo(lambda _previous: (memo.value, memo.value))
    assert memo.value == 0
    source, node = node_of(vm, "a"), memo._node
    vm.set(a=3)
    before = (node.value, node.version, list(node.sources), dict(source.observers))
    calls.clear()
    with _held(vm._change):
        assert (memo.value, outer.value, memo.peek()) == (6, (6, 6), 6)
        assert (node.value, node.version, node.sources, source.observers) == before
        assert len(calls) == 3
        assert graph.probe(lambda: memo.value).reads == [node]
    assert (memo.value, node.value) == (6, 6)


def test_r18_4_a_clean_value_and_a_failing_one() -> None:
    """R18.4, R16.1, R5.6."""
    vm, gone = Sum(), Sum()
    activate(vm)
    activate(gone)
    gone.set(a=4)
    gone.dispose()
    failing = vm._memo(lambda _previous: 1 // vm.a)
    with _held(vm._change):
        assert (vm.b, gone.b) == (1, 5)
        with pytest.raises(ZeroDivisionError):
            _ = failing.value


def test_r18_4_without_a_holder_a_read_memoizes() -> None:
    """Decision rule 1: also a memo that no eager node reads."""
    vm = Sum()
    calls: list[int] = []

    def double(_previous: object) -> int:
        calls.append(1)
        return 2 * vm.a

    memo = vm._memo(double)
    vm.set(a=2)
    assert (memo.value, memo.value, len(calls)) == (4, 4, 1)
    assert gate.DRAIN.holder is None


def test_r18_3_a_getter_can_wait_for_the_read_of_another_thread() -> None:
    """R18.3: no lock is held while a getter runs."""
    vm, other = Sum(), Sum()
    activate(vm)
    activate(other)
    read: list[int] = []

    def evaluating(a: int) -> None:
        if a == 1:
            worker = _Worker(lambda: read.append(other.b))
            worker.finish()

    vm.evaluating = evaluating
    vm.set(a=1)
    assert (vm.b, read) == (2, [1])


@pytest.mark.usefixtures("native_tracking")
def test_r18_7_a_library_call_inside_a_frame_records_nothing_of_its_callbacks() -> None:
    """R18.7, R5.7: an observer that the call runs inline reads state."""
    vm, other = Host(), Host(name="other")
    seen: list[int] = []
    other.hub.messages.subscribe(lambda _message: seen.append(other.n))
    runs: list[int] = []

    def run() -> None:
        runs.append(vm.n)
        other.construct()

    vm._effect(run)
    vm.construct()
    assert seen
    other.set(n=1)
    vm.set(n=1)
    assert runs == [0, 1]


# ── Sends and publications (R18.8) ───────────────────────────────────────────


@pytest.mark.usefixtures("native_tracking")
def test_r18_8_a_send_waits_behind_the_queued_announcements_of_its_view_model() -> None:
    """R18.8, R9.8."""
    hub = MessageHub()
    vm = Sum(hub)
    log = messages(hub, "sum")
    activate(vm)
    queued = threading.Event()
    waiting = threading.Event()

    def on_next(message: object) -> None:
        if getattr(message, "property_name", None) == "a":
            queued.set()
            assert wait_event(waiting)

    hub.messages.subscribe(on_next)
    drainer = _Worker(lambda: vm.set(a=1))
    assert wait_event(queued)
    sender = _Worker(lambda: vm._notify_property_changed("hand"))
    _waits_then(sender, waiting.set)
    drainer.finish()
    sender.finish()
    assert log == ["sum.a", "sum.b", "sum.hand"]


@pytest.mark.usefixtures("native_tracking")
def test_r18_8_a_refused_send_is_queued_behind_the_announcements() -> None:
    """R18.8: with nothing queued it goes at once."""
    cycle = Cycle()
    late = Sum(cycle.hub, "late")
    activate(late)

    def announced() -> None:
        cycle.log.append("queued")

    def inside() -> None:
        late._notify_property_changed("first")
        assert not graph._has_requests()
        graph.enqueue(graph.QueueEntry("announce", state_of(late), "x", object(), announced))
        late._notify_property_changed("second")
        assert graph._has_requests()

    cycle.run(inside)
    assert cycle.log == ["sum.a", "sum.b", "sent", "late.first", "queued", "late.second"]


@pytest.mark.parametrize("tracking", [True, False])
def test_r18_8_an_add_waits_for_the_drain_only_with_native_tracking(
    tracking: bool, request: pytest.FixtureRequest, monkeypatch: pytest.MonkeyPatch
) -> None:
    """R18.8, R15.2 and Decision rule 4."""
    request.getfixturevalue("native_tracking" if tracking else "native_tracking_off")
    hub = MessageHub()

    class Sized(CompositeVM[ComponentVM]):
        title: str

        def __init__(self) -> None:
            super().__init__(name="shelf", children=list, **services(hub))
            self.set = self._observable(title="a")
            self._computed("size")

        @property
        def size(self) -> int:
            return len(self)

    shelf = Sized()
    shelf.construct()
    log: list[str] = []
    hub.messages.subscribe(
        lambda message: log.append(getattr(message, "property_name", type(message).__name__))
    )
    child = ComponentVM(name="child", **services(hub))
    requests = WaitRequests(monkeypatch)
    wrote, leave = threading.Event(), threading.Event()

    def hold() -> None:
        with shelf._change():
            shelf.set(title="b")
            wrote.set()
            assert wait_event(leave)

    holder = _Worker(hold)
    assert wait_event(wrote)
    adder = _Worker(lambda: shelf.append(child))
    assert adder.ident is not None
    if tracking:
        _waits_then(adder, lambda: None)
        assert (len(shelf._children), log) == (0, [])
    else:
        adder.finish()
        assert (len(shelf), requests.of(adder.ident)) == (1, [])
    leave.set()
    holder.finish()
    adder.finish()
    if tracking:
        assert log[0] == "title"
        assert log.index("CollectionChangedMessage") < log.index("size")


# ── The foreign dispose (R13.4) ──────────────────────────────────────────────


@pytest.mark.usefixtures("native_tracking")
@pytest.mark.parametrize("hook", ["construct", "destruct"])
def test_r13_4_a_dispose_during_a_hook_of_another_thread(hook: str) -> None:
    """R13.4: teardown, queued announcement, Disposed, hook, member, cleanup, resources."""
    hub = MessageHub()
    log: list[str] = []
    vm = Host(hub, "vm", log=log)
    member = vm._member(Leaf(log=[], name="leaf", **services(hub)))
    vm._own(lambda: log.append("owned"))
    # An alive reaction whose stop logs: it is torn down at the dispose() call (step 2).
    reaction = SetupReaction(state_of(vm), lambda: lambda: log.append("teardown"))
    reaction.alive = True
    state_of(vm).reactions.append(reaction)
    trigger = Host(hub, "trigger")
    entered, leave = threading.Event(), threading.Event()

    def body() -> None:
        entered.set()
        assert wait_event(leave)
        log.append("hook ends")

    if hook == "destruct":
        vm.construct()
    vm.on[hook] = body
    log.clear()

    def on_next(message: object) -> None:
        if getattr(message, "sender", None) is trigger and hasattr(message, "property_name"):
            vm.set(n=1)
            vm.dispose()

    def watch(source: ComponentVM) -> None:
        # The local surface: the hub queues what an observer sends.
        def on_name(name: str) -> None:
            if name == "n":
                log.append("announced")
            elif name == "status" and source._status is ConstructionStatus.DISPOSED:
                log.append(f"{source.name} disposed")

        source._property_changed_subject.subscribe(on_name)

    hub.messages.subscribe(on_next)
    watch(vm)
    watch(member)
    lifecycle = _Worker(vm.construct if hook == "construct" else vm.destruct)
    assert wait_event(entered)
    disposer = _Worker(lambda: trigger.set(n=1))
    _waits_then(disposer, leave.set)
    disposer.finish()
    lifecycle.finish()
    assert [entry for entry in log if entry != f"vm.{hook}"] == [
        "teardown",
        "announced",
        "vm disposed",
        "hook ends",
        "leaf disposed",
        "vm.dispose",
        "owned",
    ]


@pytest.mark.usefixtures("native_tracking")
@pytest.mark.parametrize("container", [False, True])
def test_r13_4_a_hook_that_ends_during_the_teardown_publishes_no_status(container: bool) -> None:
    """Decision rule 5: Disposed is the next and last status."""
    hub = MessageHub()
    vm: Host | Shelf = (
        Shelf(log=[], name="vm", children=list, **services(hub)) if container else Host(hub, "vm")
    )
    entered, end_hook, ended = threading.Event(), threading.Event(), threading.Event()
    cleaning = threading.Event()

    def cleanup() -> None:
        cleaning.set()
        assert wait_event(ended)

    def body() -> None:
        entered.set()
        assert wait_event(end_hook)

    vm.on["construct"] = body
    statuses: list[object] = []

    def on_next(message: object) -> None:
        if getattr(message, "sender", None) is vm and hasattr(message, "status"):
            statuses.append(message.status)

    hub.messages.subscribe(on_next)
    # An alive reaction whose teardown runs a cleanup.
    reaction = SetupReaction(record_of(vm), lambda: cleanup)
    reaction.alive = True
    record_of(vm).reactions.append(reaction)
    lifecycle = _Worker(vm.construct)
    assert wait_event(entered)
    disposer = _Worker(vm.dispose)
    assert wait_event(cleaning)
    end_hook.set()
    lifecycle.finish()
    ended.set()
    disposer.finish()
    assert statuses == [ConstructionStatus.CONSTRUCTING, ConstructionStatus.DISPOSED]


# ── Members (R18.9) ──────────────────────────────────────────────────────────


def test_r18_9_a_walk_and_a_disposal_of_a_member_on_two_threads() -> None:
    """R18.9: a snapshot; no walk that starts after Disposed visits the member."""
    for _ in range(200):
        owner = Host(name="owner")
        members = [
            owner._member(Leaf(log=[], name=f"m{index}", **services())) for index in range(5)
        ]
        start = threading.Barrier(2)

        def dispose(member: Leaf = members[2], start: threading.Barrier = start) -> None:
            start.wait()
            member.dispose()

        worker = _Worker(dispose)
        start.wait()
        visited = [vm.name for vm in walk(owner)]
        assert len(visited) == len(set(visited))
        worker.finish()
        assert [vm.name for vm in walk(owner)] == ["owner", "m0", "m1", "m3", "m4"]


# ── Diagnostics (R19.12) ─────────────────────────────────────────────────────


def test_r19_12_a_check_waits_for_the_change_scope_of_another_thread(reports: Reports) -> None:
    """R19.12, R18.1."""
    vm = Sum()
    activate(vm)
    reports.advance()
    _ = vm.b
    checked: list[bool] = []
    vm.evaluating = lambda _a: checked.append(gate.holds())
    with _held(vm._change):
        worker = _Worker(reports.advance)
        _waits_then(worker, lambda: None)
        assert checked == []
    worker.finish()
    assert checked == [True]


def test_r19_12_a_refused_check_runs_on_the_drainer(reports: Reports) -> None:
    """R19.12, R18.2: after what it delivers."""
    cycle = Cycle()
    checked: list[int] = []
    late = Sum(cycle.hub, "late")
    activate(late)
    _ = late.b
    late.evaluating = checked.append

    def inside() -> None:
        reports.advance()
        assert checked == []

    cycle.run(inside)
    assert checked == [0]


# ── The recorded wait (spec/03 §4.1) ─────────────────────────────────────────


def test_r18_2_the_wait_is_recorded_until_the_drain_is_free() -> None:
    """R18.2."""
    vm = Sum()
    with _held(vm._change):
        worker = _Worker(lambda: vm.set(a=1))
        assert worker.ident is not None
        _waits_then(worker, lambda: None)
        assert WAITS.is_waiting_for_testing(worker.ident)
    worker.finish()
    assert not WAITS.is_waiting_for_testing(worker.ident)


def test_r18_2_the_holder_releases_before_it_wakes(monkeypatch: pytest.MonkeyPatch) -> None:
    """R18.2, #1182."""
    log: list[str] = []
    release, notify = WAITS.release, gate._released.notify_all

    def on_release(resource: object) -> None:
        if resource is gate.DRAIN:
            log.append("release")
        release(resource)

    monkeypatch.setattr(WAITS, "release", on_release)

    def on_notify() -> None:
        log.append("wake")
        notify()

    monkeypatch.setattr(gate._released, "notify_all", on_notify)
    vm = Sum()
    log.clear()
    vm.set(a=1)
    assert log == ["release", "wake"]


# ── Stress ───────────────────────────────────────────────────────────────────


@pytest.mark.usefixtures("native_tracking", "tracked_predicates")
def test_a_command_and_reads_on_other_threads_follow_the_writes() -> None:
    """R18.4, R10.3: after the last write every reader agrees."""
    vm = Sum()
    activate(vm)
    command = vm._relay_command(lambda: None, lambda: vm.b % 2 == 0)
    memo = vm._memo(lambda _previous: vm.b * 2)
    raised: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: raised.append(command.can_execute()))
    done = threading.Event()

    def read() -> None:
        while not done.is_set():
            command.can_execute()
            assert memo.value % 2 == 0

    readers = [_Worker(read) for _ in range(2)]
    command.can_execute()
    for value in range(1, 400):
        vm.set(a=value)
    done.set()
    for reader in readers:
        reader.finish()
    assert (memo.value, command.can_execute()) == (800, True)
    vm.set(a=400)
    assert command.can_execute() is False
    assert raised[-1] is False


@pytest.mark.usefixtures("native_tracking")
def test_a_keyed_driver_without_an_event_loop_loads_the_last_key() -> None:
    """R14.4, R18.1: its starts run on the background loop, its rules on this thread."""
    vm = Host()
    loaded = threading.Event()

    async def load(key: int) -> int:
        await asyncio.sleep(0)
        return key

    resource: Any = vm._keyed_resource(key=lambda: vm.n, load=load, auto_load=True)

    def on_next(name: str) -> None:
        if name == "state" and resource.state.value_or(None) == 50:
            loaded.set()

    resource._property_changed_subject.subscribe(on_next)
    vm.construct()
    for value in range(1, 51):
        vm.set(n=value)
    assert wait_event(loaded)
    vm.dispose()
