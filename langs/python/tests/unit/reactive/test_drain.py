"""The drain (R8.2, R9.1 to R9.8, R16.9, R16.10, R19.11, R19.13): FIFO order without recursion,
the skip rule, disposal, the development bound and its owner, the producer flush, and failures."""

from __future__ import annotations

import logging
import re
import sys
import traceback
from functools import partial
from typing import Any

import pytest

from tests.unit.reactive.support import (
    GateOwner,
    GraphVM,
    RecordingFrame,
    StubCommand,
    StubEffect,
    activate_for_test,
    computed_node,
    hub_names,
    peek,
    queued_entries,
    read,
    signal_node,
    state_node,
    thrown_by,
    write,
)
from vmx._reactive.development import development_diagnostics_for, set_development_diagnostics
from vmx._reactive.errors import ReactiveOverflowError
from vmx._reactive.graph import (
    DRAIN_LIMIT,
    FLUSH_DEPTH_LIMIT,
    EntryKind,
    QueueEntry,
    ReactiveNode,
    change,
    drain,
    enqueue,
    enqueue_and_drain,
    flush_producer,
    run_frame,
    write_sources,
)

_OVERFLOW = re.compile(
    r"^Reactive drain processed one entry more than 10000 times; cycle involving: (.+)$"
)


#: A loop limit past the bound: a loop that the bound does not stop still ends.
_UNBOUNDED = 3 * DRAIN_LIMIT


def _repeats(error: BaseException | None) -> list[tuple[str, int]]:
    """The ``<entry> x<count>`` items of an R9.6 message."""
    assert isinstance(error, ReactiveOverflowError)
    match = _OVERFLOW.match(str(error))
    assert match is not None, str(error)
    items = [item.rsplit(" x", 1) for item in match.group(1).split(", ")]
    return [(key, int(count)) for key, count in items]


def _read_then_record(node: ReactiveNode, events: list[str], event: str = "effect") -> None:
    """An effect body that reads *node*, then records *event*."""
    read(node)
    events.append(event)


def _record_as(events: list[str], prefix: str, name: str) -> None:
    events.append(f"{prefix}:{name}")


def _loop(owner_vm: GraphVM, go: ReactiveNode, limit: float) -> tuple[ReactiveNode, StubEffect]:
    """An effect of *owner_vm* that, once *go* is true, writes its own input until *limit*."""
    count = signal_node(owner_vm.owner, "count", 0)

    def body() -> None:
        if read(go):
            current = read(count)
            if current < limit:
                write(count, current + 1)

    effect = StubEffect(owner_vm.owner, body)
    effect.start()
    return count, effect


def test_r9_1_one_queue_delivers_announce_run_and_raise_entries_in_fifo_order() -> None:
    """R9.1, R8.2: one FIFO queue holds the three entry kinds."""
    owner = GateOwner("Queue(x)")
    order: list[str] = []
    kinds: tuple[EntryKind, ...] = ("announce", "run", "raise")
    for kind in kinds:
        enqueue(QueueEntry(kind, owner, kind, object(), partial(order.append, kind)))
    drain()
    assert order == ["announce", "run", "raise"]


def test_r9_3_a_write_during_the_drain_appends_and_delivery_never_recurses() -> None:
    """R9.3, R8.2, R9.4: observers' writes settle at once and are appended; the stack stays flat."""
    vm = GraphVM("chain")
    n = state_node(vm, "n", 0)
    following = computed_node(vm, "next", lambda: read(n) + 1)
    activate_for_test(vm)
    order: list[str] = []
    depths: list[int] = []

    def on_name(name: str) -> None:
        order.append(f"{name}={peek(n) if name == 'n' else peek(following.node)}")
        if name == "n":
            depths.append(len(traceback.extract_stack()))
            if peek(n) < 5:
                write(n, peek(n) + 1)

    vm.property_changed.subscribe(on_name)
    write(n, 1)

    assert peek(n) == 5
    assert order == [
        "n=1",
        "next=3",
        "n=2",
        "next=4",
        "n=3",
        "next=5",
        "n=4",
        "next=6",
        "n=5",
        "next=6",
    ]
    assert len(set(depths)) == 1, depths
    assert queued_entries() == 0


def test_r9_2_a_queued_run_is_skipped_by_the_skip_rule() -> None:
    """R9.2: an effect that reads its own write runs once per cause; an earlier read reruns it."""
    vm = GraphVM("skip")
    x = state_node(vm, "x", 0)
    y = state_node(vm, "y", 0)
    seen: list[Any] = []
    runs: list[int] = []

    def writes_then_reads() -> None:
        runs.append(1)
        value = read(x)
        if value > 0:
            write(y, value * 2)
        seen.append(read(y))

    StubEffect(vm.owner, writes_then_reads).start()
    write(x, 1)
    assert len(runs) == 2
    assert seen == [0, 2]

    z = state_node(vm, "z", 0)
    w = state_node(vm, "w", 0)
    reads: list[Any] = []

    def reads_then_writes() -> None:
        before = read(w)
        reads.append(before)
        trigger = read(z)
        if trigger > 0 and before != trigger * 2:
            write(w, trigger * 2)

    StubEffect(vm.owner, reads_then_writes).start()
    write(z, 1)
    assert reads == [0, 0, 2]


def test_r9_2_two_effects_that_write_each_others_inputs_converge_without_the_bound() -> None:
    """R9.2, R9.6: the skip rule ends the exchange; no overflow."""
    set_development_diagnostics(True)
    vm = GraphVM("pair")
    celsius = state_node(vm, "celsius", 0)
    fahrenheit = state_node(vm, "fahrenheit", 32)
    runs: list[int] = []

    def to_fahrenheit() -> None:
        runs.append(1)
        write(fahrenheit, read(celsius) * 9 / 5 + 32)

    def to_celsius() -> None:
        runs.append(1)
        write(celsius, (read(fahrenheit) - 32) * 5 / 9)

    StubEffect(vm.owner, to_fahrenheit).start()
    StubEffect(vm.owner, to_celsius).start()
    runs.clear()

    write(celsius, 100)
    assert (peek(fahrenheit), peek(celsius)) == (212, 100)
    assert len(runs) <= 4

    write(fahrenheit, 32)
    assert peek(celsius) == 0


def test_r9_5_an_entry_of_an_owner_that_published_disposed_is_dropped() -> None:
    """R9.5, R9.2: a queued entry of a disposed owner is not delivered."""
    owner = GateOwner("Gone(queue)")
    delivered: list[str] = []
    enqueue(QueueEntry("announce", owner, "queued", object(), lambda: delivered.append("x")))
    owner.disposing = True
    drain()
    assert delivered == []


def test_r9_6_r16_9_an_effect_that_writes_what_it_reads_overflows_with_the_override_on() -> None:
    """R9.6, R16.9: the R9.6 message names the repeating reaction; the rest is abandoned."""
    set_development_diagnostics(True)
    vm = GraphVM("runaway")
    go = state_node(vm, "go", False)
    count, effect = _loop(vm, go, _UNBOUNDED)

    error = thrown_by(lambda: write(go, True))

    assert _repeats(error)[0] == (effect.key, DRAIN_LIMIT + 1)
    assert re.fullmatch(r"GraphVM\(runaway\):effect#\d+", effect.key)
    # The run that passed the bound and the rest of the queue were abandoned; the graph still works.
    assert peek(count) == DRAIN_LIMIT
    write(go, False)
    assert peek(count) == DRAIN_LIMIT


def test_r9_6_with_the_override_off_there_is_no_bound() -> None:
    """R9.6, R19.13: production has no bound; a run of 12,000 completes."""
    set_development_diagnostics(False)
    vm = GraphVM("runaway", development_diagnostics=True)
    go = state_node(vm, "go", False)
    count, _effect = _loop(vm, go, 12_000)

    write(go, True)

    assert peek(count) == 12_000


def test_r9_6_the_message_lists_the_most_repeated_entries_first() -> None:
    """R9.6: count order, not creation or first-delivery order, decides the message."""
    set_development_diagnostics(True)
    vm = GraphVM("order")
    go = signal_node(vm.owner, "go", False)
    count = signal_node(vm.owner, "count", 0)
    half = signal_node(vm.owner, "half", 0)
    # Created and delivered first, but repeated about half as often.
    slow = StubEffect(vm.owner, lambda: (read(go), read(half)))

    def fast_body() -> None:
        if read(go) and read(count) < _UNBOUNDED:
            current = read(count) + 1
            write(count, current)
            if current % 2 == 0:
                write(half, current)

    fast = StubEffect(vm.owner, fast_body)
    slow.start()
    fast.start()

    repeats = _repeats(thrown_by(lambda: write(go, True)))

    assert [key for key, _count in repeats] == [fast.key, slow.key]
    assert repeats[0][1] == DRAIN_LIMIT + 1
    assert 1 < repeats[1][1] < repeats[0][1]


def test_r9_6_the_message_names_ten_entries_at_most() -> None:
    """R9.6: at most ten repeated entries, by count, then first delivery."""
    set_development_diagnostics(True)
    vm = GraphVM("many")
    go = signal_node(vm.owner, "go", False)
    count = signal_node(vm.owner, "count", 0)
    watchers = [StubEffect(vm.owner, lambda: read(count)) for _ in range(11)]
    for watcher in watchers:
        watcher.start()

    def driver_body() -> None:
        if read(go) and read(count) < _UNBOUNDED:
            write(count, read(count) + 1)

    driver = StubEffect(vm.owner, driver_body)
    driver.start()

    repeats = _repeats(thrown_by(lambda: write(go, True)))

    assert repeats == [
        (driver.key, DRAIN_LIMIT + 1),
        *[(watcher.key, DRAIN_LIMIT) for watcher in watchers[:9]],
    ]


def test_r9_6_a_fan_out_to_many_owners_with_one_label_is_delivered_in_full() -> None:
    """R9.6: the bound counts repetitions of one entry, not of one label."""
    set_development_diagnostics(True)
    delivered: list[int] = []
    nodes: list[ReactiveNode] = []
    for _ in range(DRAIN_LIMIT + 1):
        node = ReactiveNode("state", GateOwner("Row(row)"), "s", 0)
        node.publish = lambda: delivered.append(1)
        nodes.append(node)

    assert write_sources((node, 1) for node in nodes)
    assert len(delivered) == DRAIN_LIMIT + 1


def test_r19_11_with_the_override_unset_the_bound_owner_decides() -> None:
    """R19.11: an owner whose switch is off runs 12,000 times; one whose switch is on overflows."""
    set_development_diagnostics(None)
    quiet = GraphVM("quiet", development_diagnostics=False)
    quiet_go = state_node(quiet, "go", False)
    quiet_count, _effect = _loop(quiet, quiet_go, 12_000)
    write(quiet_go, True)
    assert peek(quiet_count) == 12_000

    loud = GraphVM("loud", development_diagnostics=True)
    loud_go = state_node(loud, "go", False)
    _loop(loud, loud_go, 12_000)
    assert isinstance(thrown_by(lambda: write(loud_go, True)), ReactiveOverflowError)


@pytest.mark.parametrize(("starter_diagnostics", "overflows"), [(False, False), (True, True)])
def test_r19_11_the_owner_of_the_first_committed_node_binds_the_whole_drain(
    starter_diagnostics: bool, overflows: bool
) -> None:
    """R19.11: re-entrant writes of another owner do not change the drain's bound owner."""
    set_development_diagnostics(None)
    starter = GraphVM("starter", development_diagnostics=starter_diagnostics)
    looper = GraphVM("looper", development_diagnostics=not starter_diagnostics)
    go = state_node(starter, "go", False)
    looper_node = state_node(looper, "other", 0)
    count, _effect = _loop(looper, go, 12_000)

    error = thrown_by(lambda: write_sources([(go, True), (looper_node, 1)]))

    assert isinstance(error, ReactiveOverflowError) is overflows
    if not overflows:
        assert peek(count) == 12_000


@pytest.mark.parametrize("diagnostics", [False, True])
def test_r19_11_inside_a_change_scope_the_first_committed_node_binds_the_drain(
    diagnostics: bool,
) -> None:
    """R19.11: the scope's first commit decides the bound of the drain at its exit."""
    set_development_diagnostics(None)
    starter = GraphVM("starter", development_diagnostics=diagnostics)
    looper = GraphVM("looper", development_diagnostics=not diagnostics)
    go = state_node(starter, "go", False)
    other = state_node(looper, "other", 0)
    _loop(looper, go, 12_000)

    def scoped() -> None:
        with change():
            write(go, True)
            write(other, 1)

    assert isinstance(thrown_by(scoped), ReactiveOverflowError) is diagnostics


def test_r19_11_a_drain_without_an_owner_follows_the_dev_mode_flag() -> None:
    """R19.11: a node with no owner takes ``sys.flags.dev_mode``, the hub's default."""
    set_development_diagnostics(None)
    assert development_diagnostics_for(None) is bool(sys.flags.dev_mode)
    loud = GraphVM("loud", development_diagnostics=True)
    go = ReactiveNode("signal", None, "go", False)
    _loop(loud, go, 12_000)

    error = thrown_by(lambda: write(go, True))

    assert isinstance(error, ReactiveOverflowError) is bool(sys.flags.dev_mode)


@pytest.mark.parametrize("diagnostics", [False, True])
def test_r19_11_a_start_binds_its_drain_to_the_frames_owner(diagnostics: bool) -> None:
    """R19.11: a reaction's first run is a drain entry whose bound owner is the frame's owner."""
    set_development_diagnostics(None)
    vm = GraphVM("starter", development_diagnostics=diagnostics)
    count = signal_node(vm.owner, "count", 0)

    def body() -> None:
        current = read(count)
        if current < 12_000:
            write(count, current + 1)

    effect = StubEffect(vm.owner, body)

    assert isinstance(thrown_by(effect.start), ReactiveOverflowError) is diagnostics
    if not diagnostics:
        assert peek(count) == 12_000


def test_r19_13_the_override_decides_for_every_owner_and_none_restores_each_owner() -> None:
    """R19.13: the process-wide override wins while it is set."""
    off = GateOwner("Switch(off)", development_diagnostics=False)
    on = GateOwner("Switch(on)", development_diagnostics=True)
    set_development_diagnostics(True)
    assert development_diagnostics_for(off) is True
    set_development_diagnostics(False)
    assert development_diagnostics_for(on) is False
    assert development_diagnostics_for(None) is False
    set_development_diagnostics(None)
    assert (development_diagnostics_for(off), development_diagnostics_for(on)) == (False, True)


def test_r9_8_a_flush_delivers_the_announcements_up_to_the_owners_last_one() -> None:
    """R9.8, R9.5: also other owners' earlier announcements; a disposed owner's entry is dropped."""
    vms = {name: GraphVM(name) for name in ("q", "r", "p", "s")}
    gone = GateOwner("Gone(d)")
    events: list[str] = []
    q1 = state_node(vms["q"], "q1", 0)
    r1 = state_node(vms["r"], "r1", 0)
    p1 = state_node(vms["p"], "p1", 0)
    d1 = ReactiveNode("state", gone, "d1", 0)
    d1.publish = lambda: events.append("D:d1")
    p2 = state_node(vms["p"], "p2", 0)
    s1 = state_node(vms["s"], "s1", 0)
    StubCommand(vms["q"].owner, lambda: read(q1) >= 0, lambda: events.append("raise")).can_execute()
    StubEffect(vms["p"].owner, partial(_read_then_record, q1, events)).start()
    events.clear()
    for name, vm in vms.items():
        vm.property_changed.subscribe(partial(_record_as, events, name.upper()))

    def on_q(prop: str) -> None:
        if prop == "q1":
            gone.disposing = True
            flush_producer(vms["p"].owner)
            events.append("flushed")

    vms["q"].property_changed.subscribe(on_q)

    write_sources([(node, 1) for node in (q1, r1, p1, d1, p2, s1)])

    assert events == ["Q:q1", "R:r1", "P:p1", "P:p2", "flushed", "S:s1", "raise", "effect"]


def test_r9_8_a_flush_skips_raises_and_runs_and_finds_the_end_again_after_each_delivery() -> None:
    """R9.8: raises and runs keep their places; an announcement queued during it is delivered."""
    q = GraphVM("q")
    p = GraphVM("p")
    events: list[str] = []
    q1 = state_node(q, "q1", 0)
    p1 = state_node(p, "p1", 0)
    p2 = state_node(p, "p2", 0)
    StubCommand(q.owner, lambda: read(q1) >= 0, lambda: events.append("raise")).can_execute()
    StubEffect(p.owner, partial(_read_then_record, q1, events)).start()
    events.clear()

    def on_q(prop: str) -> None:
        events.append(f"Q:{prop}")
        write(p1, 1)
        flush_producer(p.owner)
        events.append("flushed")

    def on_p(prop: str) -> None:
        events.append(f"P:{prop}")
        if prop == "p1":
            write(p2, 1)

    q.property_changed.subscribe(on_q)
    p.property_changed.subscribe(on_p)

    write(q1, 1)

    assert events == ["Q:q1", "P:p1", "P:p2", "flushed", "raise", "effect"]


@pytest.mark.parametrize("diagnostics", [False, True])
def test_r9_6_r9_8_a_producer_flush_counts_its_deliveries_toward_the_bound(
    diagnostics: bool,
) -> None:
    """R9.6, R9.8 (#3022): a write loop inside one flush overflows; the flush never raises."""
    set_development_diagnostics(diagnostics)
    q = GraphVM("q")
    p = GraphVM("p")
    q1 = state_node(q, "q1", 0)
    p1 = state_node(p, "p1", 0)
    flush_errors: list[BaseException | None] = []

    def on_q(prop: str) -> None:
        if prop == "q1":
            flush_errors.append(thrown_by(lambda: flush_producer(p.owner)))

    q.property_changed.subscribe(on_q)

    def on_p(prop: str) -> None:
        current = peek(p1)
        if prop == "p1" and current < 12_000:
            write(p1, current + 1)

    p.property_changed.subscribe(on_p)

    error = thrown_by(lambda: write_sources([(q1, 1), (p1, 1)]))

    assert flush_errors == [None]
    if diagnostics:
        assert _repeats(error)[0] == ("GraphVM(p).p1", DRAIN_LIMIT + 1)
    else:
        assert error is None
        assert peek(p1) == 12_000


def test_r9_8_flushes_nest_at_most_32_deep() -> None:
    """R9.8: past the depth limit the entries keep their queue order for the drain."""
    q = GraphVM("q")
    p = GraphVM("p")
    q1 = state_node(q, "q1", 0)
    nodes = [state_node(p, f"p{index}", 0) for index in range(FLUSH_DEPTH_LIMIT + 8)]
    delivered: list[str] = []
    depth = {"now": 0, "max": 0}

    def on_p(prop: str) -> None:
        delivered.append(prop)
        depth["now"] += 1
        depth["max"] = max(depth["max"], depth["now"])
        flush_producer(p.owner)
        depth["now"] -= 1

    q.property_changed.subscribe(lambda prop: flush_producer(p.owner))
    p.property_changed.subscribe(on_p)

    write_sources([(q1, 1), *[(node, 1) for node in nodes]])

    assert depth["max"] == FLUSH_DEPTH_LIMIT
    assert delivered == [node.name for node in nodes]


def test_r9_8_a_failing_flush_delivery_is_logged_and_the_flush_continues(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R9.8, R16.10: a flush runs inside its owner's send; a failure is logged (stream-fed)."""
    q = GraphVM("q")
    p = GraphVM("p")
    q1 = state_node(q, "q1", 0)
    p1 = state_node(p, "p1", 0)
    p2 = state_node(p, "p2", 0)
    delivered: list[str] = []

    def on_p(prop: str) -> None:
        delivered.append(prop)
        if prop == "p1":
            raise RuntimeError("flushed observer failed")

    q.property_changed.subscribe(lambda prop: flush_producer(p.owner))
    p.property_changed.subscribe(on_p)

    with caplog.at_level(logging.ERROR, logger="vmx._reactive.graph"):
        write_sources([(q1, 1), (p1, 1), (p2, 1)])

    assert delivered == ["p1", "p2"]
    records = [r for r in caplog.records if getattr(r, "vmx_channel", None) == "ReactiveGraph"]
    assert len(records) == 1
    assert records[0].exc_info is not None
    assert str(records[0].exc_info[1]) == "flushed observer failed"


def test_r16_10_failing_observers_do_not_stop_the_drain_and_the_first_is_raised() -> None:
    """R16.10 (Python): each failure is caught; the first is raised once the queue is empty."""
    vm = GraphVM("failing")
    a = state_node(vm, "a", 0)
    b = state_node(vm, "b", 0)
    c = state_node(vm, "c", 0)
    hub = hub_names(vm.message_hub)
    local: list[str] = []

    def on_name(name: str) -> None:
        local.append(name)
        if name in ("a", "b"):
            raise RuntimeError(f"observer of {name} failed")

    vm.property_changed.subscribe(on_name)

    with pytest.raises(RuntimeError, match="observer of a failed"):
        write_sources([(a, 1), (b, 1), (c, 1)])

    assert hub == ["failing.a", "failing.b", "failing.c"]
    assert local == ["a", "b", "c"]


def test_r16_10_a_failing_run_does_not_stop_the_drain_and_the_frame_stays_subscribed() -> None:
    """R16.10, R9.2: the failure reaches the writer after the queue; the frame keeps its reads."""
    vm = GraphVM("failing-run")
    x = state_node(vm, "x", 1)
    ran: list[str] = []

    def first_body() -> None:
        if read(x) == 2:
            raise ValueError("effect failed")
        ran.append("first")

    first = StubEffect(vm.owner, first_body)
    second = StubEffect(vm.owner, partial(_read_then_record, x, ran, "second"))
    first.start()
    second.start()
    ran.clear()

    with pytest.raises(ValueError, match="effect failed"):
        write(x, 2)
    assert ran == ["second"]
    assert first.sources == [x]

    write(x, 3)
    assert ran == ["second", "first", "second"]


def test_r9_6_r16_10_an_overflow_takes_precedence_over_a_delivery_failure() -> None:
    """R16.10: the overflow is raised instead of the drain's first failure."""
    set_development_diagnostics(True)
    vm = GraphVM("both")
    go = state_node(vm, "go", False)

    def failing(name: str) -> None:
        if name == "go":
            raise RuntimeError("observer failed")

    vm.property_changed.subscribe(failing)
    _loop(vm, go, _UNBOUNDED)

    assert isinstance(thrown_by(lambda: write(go, True)), ReactiveOverflowError)


def test_r9_2_r13_2_enqueue_and_drain_waits_for_an_open_scope_and_binds_the_first_owner() -> None:
    """R9.2, R13.2, R19.11: entries queued outside a settle drain now, or when the scope exits."""
    set_development_diagnostics(None)
    order: list[str] = []
    owner = GateOwner("Entries(x)", development_diagnostics=False)
    entries = [
        QueueEntry("run", owner, name, object(), partial(order.append, name))
        for name in ("first", "second")
    ]

    with change():
        enqueue_and_drain(entries)
        assert order == []
    assert order == ["first", "second"]

    loud = GraphVM("loud", development_diagnostics=True)
    count = signal_node(loud.owner, "count", 0)
    effect = StubEffect(loud.owner, lambda: write(count, min(read(count) + 1, _UNBOUNDED)))
    effect.dirty = True
    error = thrown_by(lambda: enqueue_and_drain([effect.run_entry()]))
    assert isinstance(error, ReactiveOverflowError)


class _Stop(BaseException):
    """A control-flow exception that is no ``Exception``, as ``KeyboardInterrupt`` is."""


def test_r16_10_a_base_exception_abandons_the_rest_of_the_queue() -> None:
    """R16.10: only an ``Exception`` lets the drain go on; a ``KeyboardInterrupt`` stops it."""
    vm = GraphVM("stop")
    a = state_node(vm, "a", 0)
    b = state_node(vm, "b", 0)
    local: list[str] = []

    def on_name(name: str) -> None:
        local.append(name)
        if name == "a":
            raise _Stop

    vm.property_changed.subscribe(on_name)

    with pytest.raises(_Stop):
        write_sources([(a, 1), (b, 1)])
    assert local == ["a"]

    write(b, 2)
    assert local == ["a", "b"]


def test_r19_11_a_failing_owner_switch_leaves_the_drain_usable() -> None:
    """R19.11: a switch that raises fails that drain before it starts; the next drain delivers."""

    class BrokenSwitch:
        label = "Broken(x)"
        disposing = False

        @property
        def development_diagnostics(self) -> bool:
            raise RuntimeError("no hub")

    set_development_diagnostics(None)
    broken = ReactiveNode("state", BrokenSwitch(), "s", 0)
    delivered: list[str] = []
    broken.publish = partial(delivered.append, "broken")
    vm = GraphVM("next")
    other = state_node(vm, "other", 0)
    other.publish = partial(delivered.append, "other")

    with pytest.raises(RuntimeError, match="no hub"):
        write(broken, 1)
    assert delivered == []

    write(other, 1)
    assert delivered == ["broken", "other"]


def test_r5_8_deliveries_of_the_drain_and_of_a_flush_run_untracked() -> None:
    """R5.8: an observer never records into the frame of the code that caused the delivery."""
    vm = GraphVM("untracked")
    p = GraphVM("p")
    s = state_node(vm, "s", 0)
    p1 = state_node(p, "p1", 0)
    seen = state_node(vm, "seen", 0)
    flushed = state_node(vm, "flushed", 0)
    vm.property_changed.subscribe(lambda _name: read(seen))
    p.property_changed.subscribe(lambda _name: read(flushed))
    frame = RecordingFrame()

    run_frame(frame, lambda: (read(s), write(s, 1)), evaluation=False)
    assert frame.sources == [s]

    def effect_body() -> None:
        read(s)
        write(p1, 1)
        flush_producer(p.owner)

    effect = StubEffect(vm.owner, effect_body)
    effect.start()
    assert effect.sources == [s]
