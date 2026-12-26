"""Unit tests for observe_property: the typed value stream of one VM property.

Each test names the rule of spec chapter 05 §2.4 (ADR-0335) it covers.
"""

from __future__ import annotations

from threading import Event, Thread, current_thread
from typing import Any

from tests.liveness import join_thread, wait_event
from vmx import MessageHub, RxDispatcher, observe_property
from vmx.components import ComponentVM
from vmx.lifecycle.status import ConstructionStatus


class _CounterVM(ComponentVM):
    """A leaf VM with two settable properties and a notify-without-change hook."""

    def __init__(self) -> None:
        super().__init__(
            name="counter", hint="", hub=MessageHub(), dispatcher=RxDispatcher.immediate()
        )
        self._count = 0
        self._tag = "a"

    @property
    def count(self) -> int:
        return self._count

    @count.setter
    def count(self, value: int) -> None:
        if value == self._count:
            return
        self._count = value
        self._notify_property_changed("count")

    @property
    def tag(self) -> str:
        return self._tag

    @tag.setter
    def tag(self, value: str) -> None:
        if value == self._tag:
            return
        self._tag = value
        self._notify_property_changed("tag")

    def notify_count_without_change(self) -> None:
        self._notify_property_changed("count")


class _Recorder:
    """Collects the three notifications of one subscription."""

    def __init__(self) -> None:
        self.values: list[Any] = []
        self.errors: list[Exception] = []
        self.completed = False

    def on_next(self, value: Any) -> None:
        self.values.append(value)

    def on_error(self, error: Exception) -> None:
        self.errors.append(error)

    def on_completed(self) -> None:
        self.completed = True

    def subscribe(self, stream: Any) -> Any:
        return stream.subscribe(
            on_next=self.on_next, on_error=self.on_error, on_completed=self.on_completed
        )


def test_rule_1_first_value_is_the_current_value_before_subscribe_returns() -> None:
    vm = _CounterVM()
    vm.count = 2
    recorder = _Recorder()

    recorder.subscribe(observe_property(vm, "count"))

    assert recorder.values == [2]
    vm.dispose()


def test_rule_2_a_different_value_is_emitted() -> None:
    vm = _CounterVM()
    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count"))

    vm.count = 5

    assert recorder.values == [0, 5]
    vm.dispose()


def test_rule_2_an_equal_value_emits_nothing() -> None:
    vm = _CounterVM()
    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count"))

    vm.notify_count_without_change()

    assert recorder.values == [0]
    vm.dispose()


def test_rule_2_custom_equality_suppresses_a_custom_equal_value() -> None:
    vm = _CounterVM()
    recorder = _Recorder()
    stream = observe_property(vm, "count", equality=lambda a, b: abs(a - b) < 2)
    recorder.subscribe(stream)

    vm.count = 1
    vm.count = 2

    assert recorder.values == [0, 2]
    vm.dispose()


def test_rule_2_getter_provides_the_value() -> None:
    vm = _CounterVM()
    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count", lambda view: view.count * 10))

    vm.count = 3

    assert recorder.values == [0, 30]
    vm.dispose()


def test_rule_3_another_name_emits_nothing_and_does_not_read_the_property() -> None:
    vm = _CounterVM()
    reads: list[int] = []

    def read(view: _CounterVM) -> int:
        reads.append(1)
        return view.count

    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count", read))
    reads_after_subscribe = len(reads)

    vm.tag = "b"

    assert recorder.values == [0]
    assert len(reads) == reads_after_subscribe
    vm.dispose()


def test_rule_4_each_subscription_has_its_own_baseline() -> None:
    vm = _CounterVM()
    first = _Recorder()
    second = _Recorder()
    first.subscribe(observe_property(vm, "count"))

    vm.count = 3
    second.subscribe(observe_property(vm, "count"))
    vm.count = 4

    assert first.values == [0, 3, 4]
    assert second.values == [3, 4]
    vm.dispose()


def test_rule_5_disposal_completes_the_stream() -> None:
    vm = _CounterVM()
    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count"))

    vm.dispose()

    assert recorder.completed is True
    assert recorder.errors == []


def test_rule_5_is_constructed_receives_false_before_completion() -> None:
    vm = _CounterVM()
    vm.construct()
    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "is_constructed"))

    vm.dispose()

    assert recorder.values == [True, False]
    assert recorder.completed is True


def test_rule_5_subscription_after_disposal_emits_nothing_and_completes() -> None:
    vm = _CounterVM()
    reads: list[int] = []
    vm.dispose()
    assert vm.status is ConstructionStatus.DISPOSED

    def read(view: _CounterVM) -> int:
        reads.append(1)
        return view.count

    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count", read))

    assert recorder.values == []
    assert recorder.completed is True
    assert reads == []


def test_rule_6_disposed_subscription_receives_nothing_more() -> None:
    vm = _CounterVM()
    reads: list[int] = []

    def read(view: _CounterVM) -> int:
        reads.append(1)
        return view.count

    recorder = _Recorder()
    subscription = recorder.subscribe(observe_property(vm, "count", read))
    subscription.dispose()
    reads_after_dispose = len(reads)

    vm.count = 9

    assert recorder.values == [0]
    assert len(reads) == reads_after_dispose
    vm.dispose()


def test_rule_7_getter_failure_at_a_change_ends_the_subscription_with_an_error() -> None:
    vm = _CounterVM()

    def read(view: _CounterVM) -> int:
        if view.count == 3:
            raise RuntimeError("getter failed")
        return view.count

    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count", read))

    vm.count = 3  # the setter must not see the getter failure
    vm.count = 4

    assert recorder.values == [0]
    assert [str(error) for error in recorder.errors] == ["getter failed"]
    assert recorder.completed is False
    vm.dispose()


def test_rule_7_getter_failure_at_subscribe_is_an_error_without_a_value() -> None:
    vm = _CounterVM()

    def read(view: _CounterVM) -> int:
        raise RuntimeError("getter failed")

    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count", read))

    assert recorder.values == []
    assert [str(error) for error in recorder.errors] == ["getter failed"]
    vm.count = 1
    assert recorder.values == []
    vm.dispose()


def test_rule_7_equality_failure_ends_the_subscription_with_an_error() -> None:
    vm = _CounterVM()

    def equal(a: int, b: int) -> bool:
        raise RuntimeError("equality failed")

    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count", equality=equal))

    vm.notify_count_without_change()

    assert recorder.values == [0]
    assert [str(error) for error in recorder.errors] == ["equality failed"]
    vm.count = 2
    assert recorder.values == [0]
    vm.dispose()


def test_rule_7_failing_subscription_does_not_break_a_second_subscriber() -> None:
    vm = _CounterVM()

    def read(view: _CounterVM) -> int:
        if view.count == 1:
            raise RuntimeError("getter failed")
        return view.count

    failing = _Recorder()
    healthy = _Recorder()
    failing.subscribe(observe_property(vm, "count", read))
    healthy.subscribe(observe_property(vm, "count"))

    vm.count = 1
    vm.count = 2

    assert failing.values == [0]
    assert len(failing.errors) == 1
    assert healthy.values == [0, 1, 2]
    vm.dispose()


def test_rule_8_a_change_during_the_baseline_read_is_delivered_after_the_baseline() -> None:
    vm = _CounterVM()
    calls = [0]

    def getter(source: _CounterVM) -> int:
        value = source.count
        calls[0] += 1
        if calls[0] == 1:
            # Another thread changes the property while the baseline read runs.
            other = Thread(target=lambda: setattr(source, "count", 5), daemon=True)
            other.start()
            join_thread(other)
            assert not other.is_alive(), "the change does not wait for the baseline read"
        return value

    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count", getter))

    assert recorder.values == [0, 5]
    vm.dispose()


def test_rule_8_a_read_that_a_newer_change_overtook_is_not_delivered() -> None:
    vm = _CounterVM()
    held = Event()
    hold = Event()

    def getter(source: _CounterVM) -> int:
        value = source.count
        if current_thread().name == "slow":
            held.set()
            assert wait_event(hold)
        return value

    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count", getter))
    slow = Thread(target=lambda: setattr(vm, "count", 1), name="slow", daemon=True)
    slow.start()
    try:
        assert wait_event(held)
        # The slow thread read 1 and has not stored it. This change overtakes it.
        vm.count = 2
    finally:
        hold.set()
    join_thread(slow)

    assert not slow.is_alive()
    assert recorder.values == [0, 2]
    vm.dispose()


def test_rule_8_overlapping_notifications_deliver_no_older_value_last() -> None:
    vm = _CounterVM()
    first_held, first_release = Event(), Event()
    second_ready, second_release = Event(), Event()

    def getter(source: _CounterVM) -> int:
        if current_thread().name == "first":
            first_held.set()
            assert wait_event(first_release)
        value = source.count
        if current_thread().name == "second":
            second_ready.set()
            assert wait_event(second_release)
        return value

    recorder = _Recorder()
    recorder.subscribe(observe_property(vm, "count", getter))
    first = Thread(target=lambda: setattr(vm, "count", 1), name="first", daemon=True)
    second = Thread(target=vm.notify_count_without_change, name="second", daemon=True)
    try:
        first.start()
        assert wait_event(first_held)
        second.start()
        assert wait_event(second_ready)
        vm._count = 2  # changed, and not announced yet
        first_release.set()
        join_thread(first)
    finally:
        first_release.set()
        second_release.set()
    join_thread(second)

    assert not first.is_alive() and not second.is_alive()
    assert recorder.values == [0, 2]
    vm.dispose()


def test_rule_8_changes_that_a_subscriber_makes_are_delivered_one_at_a_time() -> None:
    vm = _CounterVM()
    trace: list[str] = []

    def on_next(value: int) -> None:
        trace.append(f"{value}:start")
        if value == 1:
            vm.count = 2
            vm.count = 3
        trace.append(f"{value}:end")

    observe_property(vm, "count").subscribe(on_next)
    vm.count = 1

    assert trace == [f"{value}:{edge}" for value in range(4) for edge in ("start", "end")]
    vm.dispose()
