"""Errors (R6.10, R16.1 to R16.3, R16.7, R16.11): error states and their equality, reports on
the stream-fed route, writes in evaluation frames, and equalities that read, write or raise."""

from __future__ import annotations

import gc
import logging
import operator
import traceback
import weakref
from typing import Any

import pytest

from tests.unit.reactive.support import (
    GraphVM,
    StubCommand,
    StubEffect,
    activate_for_test,
    computed_node,
    hub_names,
    memo_node,
    peek,
    pending_derived,
    read,
    state_node,
    thrown_by,
    write,
)
from vmx._reactive.development import set_development_diagnostics
from vmx._reactive.equality import errors_equal
from vmx._reactive.errors import ReactiveWriteError
from vmx._reactive.graph import bump_versions, change, write_sources

_LOGGER = "vmx._reactive.graph"


def _reports(caplog: pytest.LogCaptureFixture) -> list[str]:
    """The errors logged on the graph's stream-fed route (ADR-0279), in order."""
    return [
        str(record.exc_info[1])
        for record in caplog.records
        if getattr(record, "vmx_channel", None) == "ReactiveGraph" and record.exc_info
    ]


@pytest.mark.parametrize("development", [True, False])
def test_r16_7_writes_inside_a_computed_or_a_predicate_raise_and_apply_nothing(
    development: bool,
) -> None:
    """R16.7, R6.2: a write, an invalidation and ``change()`` raise ``ReactiveWriteError``."""
    set_development_diagnostics(development)
    vm = GraphVM("writer")
    n = state_node(vm, "n", 1)

    def writes() -> Any:
        write(n, 2)
        return read(n)

    def scoped() -> int:
        with change():
            return 0

    derived = [
        computed_node(vm, "writes", writes),
        computed_node(vm, "bumps", lambda: bump_versions([n])),
        computed_node(vm, "scoped", scoped),
    ]
    activate_for_test(vm)
    command = StubCommand(vm.owner, lambda: write(n, 5))
    names = hub_names(vm.message_hub)

    for item in derived:
        with pytest.raises(ReactiveWriteError):
            read(item.node)
    with pytest.raises(ReactiveWriteError):
        command.can_execute()
    assert (peek(n), n.version) == (1, 0)
    assert names == []


def test_r16_1_r16_3_error_transitions_are_announced_and_reported_once_each(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.1 to R16.3, R6.5: into, between and out of errors; a direct read reports nothing."""
    vm = GraphVM("source")
    level = state_node(vm, "level", 1)
    calls: list[int] = []

    def reading() -> Any:
        calls.append(1)
        if read(level) < 0:
            raise ValueError(f"bad level {read(level)}")
        return read(level)

    reading_node = computed_node(vm, "reading", reading)

    def label() -> str:
        try:
            return f"ok {read(reading_node.node)}"
        except ValueError:
            return "fault"

    computed_node(vm, "label", label)
    activate_for_test(vm)
    names = hub_names(vm.message_hub)

    with caplog.at_level(logging.ERROR, logger=_LOGGER):
        write(level, -1)
        assert names == ["source.level", "source.reading", "source.label"]
        assert _reports(caplog) == ["bad level -1"]

        names.clear()
        write(level, -2)
        assert names == ["source.level", "source.reading"]
        assert _reports(caplog) == ["bad level -1", "bad level -2"]

        calls.clear()
        for _ in range(2):
            with pytest.raises(ValueError, match="bad level -2"):
                read(reading_node.node)
        assert len(calls) == 2
        assert _reports(caplog) == ["bad level -1", "bad level -2"]

        names.clear()
        write(level, 3)
        assert names == ["source.level", "source.reading", "source.label"]
        assert read(reading_node.node) == 3


def test_r16_2_the_same_type_and_args_keep_one_error_state_and_are_not_announced_again(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.2, R16.3: a computed that fails with an equal error keeps one state; no report."""
    vm = GraphVM("same")
    other = state_node(vm, "other", 1)

    def failing() -> Any:
        read(other)
        raise ValueError("fixed", 1)

    failing_node = computed_node(vm, "failing", failing)
    with caplog.at_level(logging.ERROR, logger=_LOGGER):
        activate_for_test(vm)
        version = failing_node.node.version
        names = hub_names(vm.message_hub)

        write(other, 2)
        write(other, 3)

    assert names == ["same.other", "same.other"]
    assert failing_node.node.version == version
    # A throwing baseline leaves an error node, with no report and no announcement (R16.3).
    assert _reports(caplog) == []


def test_r16_2_errors_are_equal_by_type_and_args() -> None:
    """R16.2: the same error, or the same type and ``args``; uncomparable ``args`` differ."""

    class Uncomparable:
        def __eq__(self, other: object) -> bool:
            raise TypeError("no comparison")

        __hash__ = object.__hash__

    error = ValueError("a")
    assert errors_equal(error, error)
    assert errors_equal(ValueError("a", 1), ValueError("a", 1))
    assert not errors_equal(ValueError("a"), ValueError("b"))
    assert not errors_equal(ValueError("a"), KeyError("a"))
    assert not errors_equal(ValueError("a"), None)
    assert not errors_equal(ValueError(Uncomparable()), ValueError(Uncomparable()))


def test_r16_3_each_change_into_error_or_to_another_error_is_reported_by_its_settle(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.3: one report per change that a settle finds; a direct read raises to its reader."""
    vm = GraphVM("reports")
    level = state_node(vm, "level", 1)

    def reading() -> Any:
        if read(level) < 0:
            raise ValueError(f"bad level {read(level)}")
        return read(level)

    reading_node = computed_node(vm, "reading", reading)
    activate_for_test(vm)

    with caplog.at_level(logging.ERROR, logger=_LOGGER):
        for value in (-1, -2, 3, -4):
            write(level, value)
        with pytest.raises(ValueError, match="bad level -4"):
            read(reading_node.node)

    assert _reports(caplog) == ["bad level -1", "bad level -2", "bad level -4"]


def test_r16_3_an_error_that_a_read_inside_a_change_scope_finds_is_announced_not_reported(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.3: that read is a direct read, so its error goes to its reader."""
    vm = GraphVM("scope")
    level = state_node(vm, "level", 1)

    def reading() -> Any:
        if read(level) < 0:
            raise ValueError(f"bad level {read(level)}")
        return read(level)

    reading_node = computed_node(vm, "reading", reading)
    activate_for_test(vm)
    names = hub_names(vm.message_hub)

    with caplog.at_level(logging.ERROR, logger=_LOGGER), change():
        write(level, -1)
        with pytest.raises(ValueError, match="bad level -1"):
            read(reading_node.node)

    assert names == ["scope.level", "scope.reading"]
    assert _reports(caplog) == []


def test_r16_1_a_repeated_rethrow_of_one_stored_error_keeps_its_traceback_length() -> None:
    """R16.1, R5.6: each rethrow of a stored error starts from the traceback it was caught with."""
    vm = GraphVM("traceback")
    failing = computed_node(vm, "failing", lambda: 1 / 0)
    activate_for_test(vm)
    vm.dispose()
    errors: list[BaseException] = []
    lengths: list[int] = []

    for _ in range(3):
        with pytest.raises(ZeroDivisionError) as info:
            read(failing.node)
        errors.append(info.value)
        lengths.append(len(traceback.extract_tb(info.value.__traceback__)))

    assert errors[0] is errors[1] is errors[2]
    assert len(set(lengths)) == 1, lengths


def test_r6_10_an_equality_runs_untracked_and_a_write_inside_it_raises(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R6.10, R16.11: its reads add no dependency; its write raises and counts as not equal."""
    vm = GraphVM("equality")
    gate = state_node(vm, "gate", 1)
    other = state_node(vm, "other", 1)

    def reading_equality(a: Any, b: Any) -> bool:
        read(gate)
        return bool(a == b)

    def writing_equality(_a: Any, _b: Any) -> bool:
        write(other, 2)
        return True

    target = state_node(vm, "target", 1, reading_equality)
    writing = state_node(vm, "writing", 1, writing_equality)
    effect = StubEffect(vm.owner, lambda: write(target, 2))

    effect.start()
    assert effect.sources == []
    assert gate.observers == {}
    assert peek(target) == 2

    with caplog.at_level(logging.ERROR, logger=_LOGGER):
        assert write(writing, 2) is True
    assert (peek(writing), peek(other)) == (2, 1)
    assert [record.exc_info[0] for record in caplog.records if record.exc_info] == [
        ReactiveWriteError
    ]


def test_r16_11_a_raising_equality_counts_as_not_equal_and_each_call_is_logged_once(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.11, R6.10: the write is accepted and announced; one record per call."""
    vm = GraphVM("throwing")

    def raising(_a: Any, _b: Any) -> bool:
        raise RuntimeError("equality failed")

    n = state_node(vm, "n", 1, raising)
    names = hub_names(vm.message_hub)

    with caplog.at_level(logging.ERROR, logger=_LOGGER):
        assert write(n, 1) is True
        assert write(n, 2) is True

    assert names == ["throwing.n", "throwing.n"]
    assert _reports(caplog) == ["equality failed", "equality failed"]


class _Box:
    """A value whose ``__eq__`` is user code that a test arms (R6.10)."""

    on_eq: Any = None

    def __init__(self, value: int) -> None:
        self.value = value

    def __eq__(self, other: object) -> bool:
        if _Box.on_eq is not None:
            _Box.on_eq(self, other)
        return isinstance(other, _Box) and other.value == self.value

    __hash__ = object.__hash__


@pytest.fixture
def armed_box() -> Any:
    yield _Box
    _Box.on_eq = None


@pytest.mark.parametrize("default", [True, False])
def test_r6_10_an_equality_that_reads_its_own_node_or_a_dependent_does_not_recurse(
    default: bool, armed_box: Any, caplog: pytest.LogCaptureFixture
) -> None:
    """R6.10, R16.8: the node is clean, with its old value, while its equality runs."""
    vm = GraphVM("reads-itself")
    n = state_node(vm, "n", 1)
    evaluations: list[int] = []
    seen: list[Any] = []

    def boxed() -> _Box:
        evaluations.append(read(n))
        return _Box(read(n) // 2)

    def custom(a: Any, b: Any) -> bool:
        seen.append((peek(box.node).value, peek(half.node)))
        return bool(a == b)

    box = computed_node(vm, "box", boxed, equals=operator.eq if default else custom)
    half = computed_node(vm, "half", lambda: read(box.node).value)
    activate_for_test(vm)
    if default:
        armed_box.on_eq = lambda _self, _other: seen.append((peek(box.node).value, peek(half.node)))
    evaluations.clear()

    with caplog.at_level(logging.ERROR, logger=_LOGGER):
        write(n, 4)

    assert evaluations == [4]
    assert seen == [(0, 0)]
    assert (peek(box.node).value, peek(half.node)) == (2, 2)
    assert caplog.records == []


def test_r6_10_a_raising_eq_during_a_settle_leaves_the_graph_consistent(armed_box: Any) -> None:
    """R6.10: ``==`` runs directly, so its error reaches the writer; the node stays dirty."""
    vm = GraphVM("raising-eq")
    n = state_node(vm, "n", 1)
    # Settled before the box in the same settle; its change marks `after` first.
    first = computed_node(vm, "first", lambda: read(n) + 1)
    box = computed_node(vm, "box", lambda: _Box(read(n) // 10))
    computed_node(vm, "after", lambda: read(first.node) * 2)
    activate_for_test(vm)
    names = hub_names(vm.message_hub)

    def fail(_self: Any, _other: Any) -> None:
        raise ValueError("eq failed")

    armed_box.on_eq = fail
    with pytest.raises(ValueError, match="eq failed"):
        write(n, 25)
    armed_box.on_eq = None

    assert peek(n) == 25
    assert names == []
    assert pending_derived() == 0
    # The box kept its old value and stays dirty, so a read evaluates it again.
    assert box.node.value.value == 0
    assert peek(box.node).value == 2
    write(n, 30)
    assert names == ["raising-eq.n", "raising-eq.first", "raising-eq.box", "raising-eq.after"]
    assert peek(box.node).value == 3


def test_r6_2_a_write_from_eq_in_a_settle_is_refused(armed_box: Any) -> None:
    """R6.2, R6.10: a user ``__eq__`` that the settle runs cannot start a nested settle."""
    vm = GraphVM("eq-writes")
    n = state_node(vm, "n", 1)
    other = state_node(vm, "other", 0)
    computed_node(vm, "box", lambda: _Box(read(n) // 10))
    activate_for_test(vm)
    armed_box.on_eq = lambda _self, _other: write(other, 1)

    error = thrown_by(lambda: write(n, 2))

    armed_box.on_eq = None
    assert isinstance(error, ReactiveWriteError)
    assert (peek(other), other.version) == (0, 0)
    assert pending_derived() == 0


def test_r6_2_a_write_from_eq_in_the_acceptance_check_is_refused(armed_box: Any) -> None:
    """R6.2, R6.10: the keys before it settle and are announced; the later keys stay unwritten."""
    vm = GraphVM("eq-writes")
    a = state_node(vm, "a", 0)
    b = state_node(vm, "b", _Box(1))
    c = state_node(vm, "c", 0)
    other = state_node(vm, "other", 0)
    names = hub_names(vm.message_hub)
    armed_box.on_eq = lambda _self, _other: write(other, 1)

    error = thrown_by(lambda: write_sources([(a, 1), (b, _Box(2)), (c, 1)]))

    armed_box.on_eq = None
    assert isinstance(error, ReactiveWriteError)
    assert names == ["eq-writes.a"]
    assert (peek(b).value, peek(c), peek(other)) == (1, 0, 0)


def test_r6_5_a_write_from_eq_in_the_changed_set_check_is_refused(armed_box: Any) -> None:
    """R6.5, R6.10: the changed-set check runs ``==`` in the settle, where a write is refused."""
    vm = GraphVM("changed-set")
    first = _Box(1)
    x = state_node(vm, "x", first)
    other = state_node(vm, "other", 0)
    calls: list[tuple[int, int]] = []

    def record(self: Any, other_box: Any) -> None:
        calls.append((self.value, other_box.value))
        if (self.value, other_box.value) == (1, 3):
            write(other, 1)

    def scoped() -> None:
        with change():
            write(x, _Box(2))
            write(x, _Box(3))
            armed_box.on_eq = record

    error = thrown_by(scoped)
    armed_box.on_eq = None

    assert isinstance(error, ReactiveWriteError)
    assert calls == [(1, 3)]
    assert peek(x).value == 3
    assert (peek(other), other.version) == (0, 0)


def test_r6_2_r7_3_when_eq_raises_in_a_multi_key_write_the_earlier_keys_settle_first(
    armed_box: Any,
) -> None:
    """R6.2, R7.3: the keys committed before the raising ``==`` are announced; then it raises."""
    vm = GraphVM("multi")
    a = state_node(vm, "a", 1)
    b = state_node(vm, "b", _Box(1))
    names = hub_names(vm.message_hub)

    def fail(_self: Any, _other: Any) -> None:
        raise ValueError("eq failed")

    armed_box.on_eq = fail
    with pytest.raises(ValueError, match="eq failed"):
        write(b, _Box(2))
    assert names == []
    with pytest.raises(ValueError, match="eq failed"):
        write_sources([(a, 2), (b, _Box(2))])
    assert names == ["multi.a"]
    assert (peek(a), peek(b).value) == (2, 1)

    # The error of ``==`` also takes precedence over a failure of the drain (R16.10).
    def failing(_name: str) -> None:
        raise RuntimeError("observer failed")

    vm.property_changed.subscribe(failing)
    with pytest.raises(ValueError, match="eq failed"):
        write_sources([(a, 3), (b, _Box(2))])
    armed_box.on_eq = None
    assert names == ["multi.a", "multi.a"]


def test_r5_6_r16_1_a_never_evaluated_node_of_a_disposed_owner_raises_on_each_read() -> None:
    """R5.6, R16.1: the direct call is not memoized, so each read calls the function again."""
    vm = GraphVM("disposed")
    calls: list[int] = []

    def failing(_previous: Any) -> Any:
        calls.append(1)
        raise ValueError("no value")

    memo = memo_node(vm, failing)
    vm.dispose()

    for _ in range(2):
        with pytest.raises(ValueError, match="no value"):
            read(memo.node)
    assert len(calls) == 2
    assert not memo.node.evaluated


def test_r6_5_a_settle_releases_the_old_values_it_kept() -> None:
    """R6.5: the settled value and the remembered comparison do not outlive the settle."""

    class Value:
        def __init__(self, n: int) -> None:
            self.n = n

    vm = GraphVM("release")
    x = state_node(vm, "x", Value(1))
    derived = computed_node(vm, "derived", lambda: Value(read(x).n * 2), equals=lambda a, b: False)
    memo = memo_node(vm, lambda _previous: Value(read(x).n + 1))
    activate_for_test(vm)
    assert peek(memo.node).n == 2
    old_values = [
        weakref.ref(peek(x)),
        weakref.ref(peek(derived.node)),
        weakref.ref(peek(memo.node)),
    ]

    with change():
        write(x, Value(5))
        assert peek(memo.node).n == 6
    gc.collect()

    assert [ref() for ref in old_values] == [None, None, None]
