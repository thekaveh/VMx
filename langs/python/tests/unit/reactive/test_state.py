"""Registered state, computeds, signals and memos on the component (R3.1 to R3.5, R3.10, R3.11).

A port of the prototype's ``state.test.ts`` (without its R3.12 case, which is
TypeScript only, and its native-node case, #2134), with the Python descriptor
rules of §4.4, the R3.3 usage errors and the R3.4 release.
"""

from __future__ import annotations

import operator
from typing import Any

import pytest

from tests.unit.reactive.support import RecordingFrame
from tests.unit.reactive.vm_support import (
    Source,
    hub_names,
    is_activated,
    node_of,
    services,
)
from vmx._reactive.activation import activate
from vmx._reactive.errors import ReactiveCycleError, ReactiveWriteError
from vmx._reactive.graph import change, run_frame
from vmx._reactive.registration import StateWriter, _RegisteredAttribute
from vmx.components.component_vm import ComponentVM
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub


class Pair(ComponentVM):
    """State ``a`` and ``b`` and the computed ``label`` over them."""

    a: int
    b: str

    def __init__(self, hub: MessageHub, name: str = "pair") -> None:
        super().__init__(name=name, **services(hub))
        self.calls = 0
        self.write: StateWriter = self._observable(a=1, b="x")
        self._computed("label")

    @property
    def label(self) -> str:
        self.calls += 1
        return f"{self.b}{self.a}"


# ── R3.1 state ───────────────────────────────────────────────────────────────


def test_r3_1_state_installs_class_data_descriptors_and_announces_nothing() -> None:
    """R3.1, §4.4: one class data descriptor per key; assignment raises; registration is silent."""
    hub = MessageHub()
    names = hub_names(hub)
    vm = Pair(hub)
    for key in ("a", "b"):
        descriptor = vars(Pair)[key]
        assert isinstance(descriptor, _RegisteredAttribute)
        assert hasattr(type(descriptor), "__set__")
    assert (vm.a, vm.b) == (1, "x")
    assert [node_of(vm, key).name for key in ("a", "b")] == ["a", "b"]
    assert node_of(vm, "a").index < node_of(vm, "b").index
    with pytest.raises(AttributeError, match="registered state; write it with its writer"):
        vm.a = 2
    assert vm.a == 1
    activate(vm)
    assert names == []


def test_r3_1_the_writer_writes_its_patch_as_one_write() -> None:
    """R3.1, R6.1: ``writer(**patch)`` writes; each announcement is hub first, then local."""
    hub = MessageHub()
    vm = Pair(hub)
    events: list[str] = []
    hub.messages.subscribe(
        lambda m: (
            events.append(f"hub:{m.property_name}")
            if isinstance(m, PropertyChangedMessage)
            else None
        )
    )
    vm.property_changed.subscribe(lambda name: events.append(f"local:{name}"))
    vm.write(a=2)
    assert events == ["hub:a", "local:a", "hub:label", "local:label"]
    events.clear()
    vm.write(b="y")
    assert vm.b == "y"
    assert events == ["hub:b", "local:b", "hub:label", "local:label"]
    assert vm.label == "y2"


def test_r3_1_the_writer_rejects_an_unknown_key_before_writing() -> None:
    """R3.1: a key the writer did not register raises the usage error and writes nothing."""
    hub = MessageHub()
    vm = Pair(hub)
    names = hub_names(hub)
    with pytest.raises(RuntimeError, match=r"Pair\(pair\): the writer has no state key 'nope'"):
        vm.write(a=5, nope=1)
    assert vm.a == 1
    assert names == []


def test_r3_1_the_descriptor_delegates_for_an_instance_that_did_not_register() -> None:
    """§4.4: another instance of the class reads, assigns and deletes the replaced attribute."""

    class Sometimes(ComponentVM):
        flag = "class default"

        def __init__(self, register: bool) -> None:
            super().__init__(name="sometimes", **services())
            if register:
                self.write = self._observable(flag="registered", other=0)

    registered = Sometimes(True)
    plain = Sometimes(False)
    assert registered.flag == "registered"
    assert plain.flag == "class default"
    assert Sometimes.flag == "class default"
    plain.flag = "own"
    assert plain.flag == "own"
    del plain.flag
    assert plain.flag == "class default"
    with pytest.raises(AttributeError, match="'Sometimes' object has no attribute 'other'"):
        _ = plain.other  # type: ignore[attr-defined]
    with pytest.raises(AttributeError, match="has no attribute 'other'"):
        _ = Sometimes.other  # type: ignore[attr-defined]
    with pytest.raises(AttributeError, match="is registered"):
        del registered.flag
    # A later instance of the same class registers like the first (R3.3, the unwrap).
    again = Sometimes(True)
    assert again.flag == "registered"


def test_r3_2_the_descriptor_of_a_computed_delegates_to_the_property_it_replaced() -> None:
    """§4.4, R3.2: an instance that did not register reads, assigns and deletes the property."""

    class Sometimes(ComponentVM):
        def __init__(self, register: bool) -> None:
            super().__init__(name="sometimes", **services())
            self.stored = 1
            if register:
                self._computed("value")

        @property
        def value(self) -> int:
            return self.stored

        @value.setter
        def value(self, value: int) -> None:
            self.stored = value

        @value.deleter
        def value(self) -> None:
            self.stored = 0

    registered = Sometimes(True)
    plain = Sometimes(False)
    assert isinstance(vars(Sometimes)["value"], _RegisteredAttribute)
    assert isinstance(Sometimes.value, property)
    plain.value = 5
    assert plain.value == 5
    del plain.value
    assert plain.value == 0
    registered.value = 4
    assert registered.value == 4
    with pytest.raises(AttributeError, match="'value' is registered"):
        del registered.value


def test_r6_2_an_equal_write_is_silent_and_a_custom_equality_decides() -> None:
    """R3.1, R6.2: an equal write announces nothing; ``equals`` decides per key."""
    hub = MessageHub()
    vm = Pair(hub)
    activate(vm)
    names = hub_names(hub)
    vm.write(a=1, b="x")
    assert names == []

    class Holder(ComponentVM):
        item: dict[str, Any]

        def __init__(self) -> None:
            super().__init__(name="holder", **services(hub))
            self.write = self._observable(
                {"item": lambda x, y: x["id"] == y["id"]}, item={"id": 1, "text": "a"}
            )

    holder = Holder()
    holder.write(item={"id": 1, "text": "changed"})
    assert names == []
    assert holder.item["text"] == "a"
    holder.write(item={"id": 2, "text": "b"})
    assert names == ["holder.item"]


def test_r6_2_writes_after_disposed_are_ignored() -> None:
    """R6.2: once Disposed is published a write is ignored, also from ``_on_dispose``."""
    hub = MessageHub()

    class Disposing(ComponentVM):
        v: int

        def __init__(self) -> None:
            super().__init__(name="disposing", **services(hub))
            self.write = self._observable(v=0)

        def _on_dispose(self) -> None:
            self.write(v=99)

    vm = Disposing()
    activate(vm)
    vm.construct()
    names = hub_names(hub)
    vm.dispose()
    vm.write(v=5)
    assert vm.v == 0
    assert names == []


def test_r6_1_a_multi_key_patch_is_one_write() -> None:
    """R3.1, R6.1, R8.1: the dependent evaluates and is announced once, after the keys by index."""
    hub = MessageHub()
    vm = Pair(hub)
    activate(vm)
    names = hub_names(hub)
    vm.calls = 0
    vm.write(b="z", a=9)
    assert vm.calls == 1
    assert names == ["pair.a", "pair.b", "pair.label"]


def test_r6_1_two_writes_are_two_settles() -> None:
    """R6.1, R7.6: nothing merges across writes."""
    hub = MessageHub()
    vm = Pair(hub)
    activate(vm)
    names = hub_names(hub)
    vm.calls = 0
    vm.write(a=2)
    vm.write(b="q")
    assert vm.calls == 2
    assert names == ["pair.a", "pair.label", "pair.b", "pair.label"]


def test_r7_1_r7_2_writes_in_one_change_scope_settle_once() -> None:
    """R7.1, R7.2: ``with self._change():`` settles once; each name is announced at most once."""
    hub = MessageHub()
    vm = Pair(hub)
    activate(vm)
    names = hub_names(hub)
    vm.calls = 0
    with vm._change():
        vm.write(a=2)
        vm.write(b="y")
        vm.write(a=3)
        assert names == []
        assert vm.label == "y3"
    assert names == ["pair.a", "pair.b", "pair.label"]
    assert vm.calls == 1
    with vm._change():
        vm.write(a=4)
        vm.write(a=3)
    assert names == ["pair.a", "pair.b", "pair.label"], "a change and its undo announce nothing"


# ── R3.2, R3.5 computeds ─────────────────────────────────────────────────────


def test_r3_2_a_computed_with_a_setter_forwards_the_assignment() -> None:
    """R3.2: an assignment to a registered computed goes to the property's setter unchanged."""
    hub = MessageHub()

    class Range(ComponentVM):
        start: int

        def __init__(self) -> None:
            super().__init__(name="range", **services(hub))
            self.write = self._observable(start=0)
            self.assigned: list[Any] = []
            self._computed("end", "length")

        @property
        def end(self) -> int:
            return self.start + 10

        @end.setter
        def end(self, value: int) -> None:
            self.assigned.append(value)
            self.write(start=value - 10)

        @property
        def length(self) -> int:
            return 10

    vm = Range()
    activate(vm)
    names = hub_names(hub)
    vm.end = 25
    assert vm.assigned == [25]
    assert vm.start == 15
    assert names == ["range.start", "range.end"]
    with pytest.raises(AttributeError, match=r"has no setter|can't set attribute"):
        vm.length = 3  # type: ignore[misc]


def test_r3_5_one_call_indexes_the_positional_names_then_the_keyword_names() -> None:
    """R3.2, R3.5, R8.1: ``_computed("y", x=eq)`` makes ``y``, then ``x`` with equality ``eq``."""
    hub = MessageHub()

    def same_decade(a: int, b: int) -> bool:
        return a // 10 == b // 10

    class Mixed(ComponentVM):
        n: int

        def __init__(self) -> None:
            super().__init__(name="mixed", **services(hub))
            self.write = self._observable(n=1)
            self._computed("y", x=same_decade)

        @property
        def x(self) -> int:
            return self.n + 1

        @property
        def y(self) -> int:
            return self.n + 2

    vm = Mixed()
    assert node_of(vm, "y").index < node_of(vm, "x").index
    assert node_of(vm, "x").equals is same_decade
    assert node_of(vm, "y").equals is operator.eq
    activate(vm)
    names = hub_names(hub)
    vm.write(n=5)
    assert names == ["mixed.n", "mixed.y"], "x stays in its decade"
    vm.write(n=15)
    assert names == ["mixed.n", "mixed.y", "mixed.n", "mixed.y", "mixed.x"]


def test_r3_7_a_base_class_and_a_subclass_register_their_own_names() -> None:
    """R3.7: two registration calls on one VM; both sets work."""
    hub = MessageHub()

    class Base(ComponentVM):
        a: int

        def __init__(self, name: str) -> None:
            super().__init__(name=name, **services(hub))
            self.set_a = self._observable(a=1)
            self._computed("double_a")

        @property
        def double_a(self) -> int:
            return self.a * 2

    class Sub(Base):
        b: int

        def __init__(self) -> None:
            super().__init__("sub")
            self.set_b = self._observable(b=1)
            self._computed("total")

        @property
        def total(self) -> int:
            return self.double_a + self.b

    vm = Sub()
    activate(vm)
    names = hub_names(hub)
    vm.set_a(a=2)
    vm.set_b(b=3)
    assert names == ["sub.a", "sub.double_a", "sub.total", "sub.b", "sub.total"]
    assert vm.total == 7
    base = Base("base")
    assert base.double_a == 2


def test_r3_2_the_node_evaluates_the_most_derived_getter_and_super_reaches_the_base() -> None:
    """R3.2: a subclass override is the getter; its ``super()`` read calls the base getter."""
    hub = MessageHub()

    class Route(ComponentVM):
        path: str

        def __init__(self, name: str) -> None:
            super().__init__(name=name, **services(hub))
            self.write = self._observable(path="/docs")
            self._computed("href")

        @property
        def href(self) -> str:
            return f"?path={self.path}"

    class SearchRoute(Route):
        @property
        def href(self) -> str:
            return f"{super().href}&q=open"

    route = Route("route")
    search = SearchRoute("search")
    activate(search)
    names = hub_names(hub)
    assert route.href == "?path=/docs"
    assert search.href == "?path=/docs&q=open"
    search.write(path="/a")
    assert names == ["search.path", "search.href"]
    assert search.href == "?path=/a&q=open"


# ── R3.3 usage errors ────────────────────────────────────────────────────────


def _misuse_class() -> Any:
    """A fresh class per test, with an accessor, a method and a field: no descriptor leaks."""

    class Misuse(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="misuse", **services())
            self.field = 3

        @property
        def accessor(self) -> int:
            return 1

        def method(self) -> int:
            return 1

    return Misuse


def _assert_nothing_registered(vm: ComponentVM) -> None:
    assert vm._reactive_state is None, "the checks run before the record is made"
    assert not any(isinstance(value, _RegisteredAttribute) for value in vars(type(vm)).values())


@pytest.mark.parametrize(
    ("misuse", "message"),
    [
        (lambda vm: vm._observable(ok=1, accessor=2), "'accessor' names an accessor on the class"),
        (lambda vm: vm._computed("ok", "method"), "'ok' is not a property with a getter"),
        (lambda vm: vm._computed("accessor", "method"), "'method' is not a property with a getter"),
        (lambda vm: vm._computed("accessor", "missing"), "'missing' is not a property"),
        (lambda vm: vm._observable(ok=1, hint="h"), "'hint' is a member of a VMx library class"),
        (lambda vm: vm._computed("accessor", "status"), "'status' is a member of a VMx library"),
        (lambda vm: vm._observable(ok=1, construct=1), "'construct' is a member of a VMx library"),
        (lambda vm: vm._observable(ok=1, field=4), "'field' is already an attribute"),
        (lambda vm: vm._computed("accessor", "accessor"), "'accessor' is already registered"),
        (lambda vm: vm._computed("accessor", accessor=operator.eq), "'accessor' is already reg"),
        (lambda vm: vm._observable({"typo": operator.eq}, ok=1), "'typo' has an equality but"),
    ],
    ids=[
        "state-names-accessor",
        "computed-names-nothing-first",
        "computed-names-a-method",
        "computed-names-nothing",
        "library-state",
        "library-computed",
        "library-method",
        "own-attribute",
        "duplicate-in-one-call",
        "duplicate-positional-and-keyword",
        "equality-of-no-key",
    ],
)
def test_r3_3_a_misuse_raises_before_anything_is_registered(misuse: Any, message: str) -> None:
    """R3.3: each misuse raises ``RuntimeError`` before any name of the call is registered."""
    vm = _misuse_class()()
    with pytest.raises(RuntimeError, match=message) as raised:
        misuse(vm)
    assert not isinstance(raised.value, ReactiveWriteError)
    assert str(raised.value).startswith("Misuse(misuse): ")
    _assert_nothing_registered(vm)


def test_r3_3_a_name_registered_by_an_earlier_call_is_a_duplicate() -> None:
    """R3.3: a name registered on this instance, as state or as a computed, is refused."""
    vm: Any = _misuse_class()()
    vm._observable(ok=1)
    with pytest.raises(RuntimeError, match="'ok' is already registered"):
        vm._observable(ok=2)
    with pytest.raises(RuntimeError, match="'ok' is already registered"):
        vm._computed("ok")
    vm._computed("accessor")
    with pytest.raises(RuntimeError, match="'accessor' is already registered"):
        vm._computed("accessor")
    assert vm.ok == 1


def test_r3_3_invalidate_of_a_name_that_is_not_a_registered_computed() -> None:
    """R3.3: ``_invalidate`` refuses state and unknown names, and writes nothing."""
    hub = MessageHub()
    vm = Pair(hub)
    activate(vm)
    vm.calls = 0
    for name in ("a", "nope"):
        with pytest.raises(RuntimeError, match=f"'{name}' is not a registered computed"):
            vm._invalidate("label", name)
    assert vm.calls == 0
    with pytest.raises(RuntimeError, match=r"ComponentVM\(bare\): 'x' is not a registered"):
        ComponentVM(name="bare", **services())._invalidate("x")


@pytest.mark.parametrize(
    "register",
    [
        lambda vm: vm._observable(x=1),
        lambda vm: vm._computed("accessor"),
        lambda vm: vm._signal(1),
        lambda vm: vm._memo(lambda _previous: 1),
        lambda vm: vm._invalidate(),
        lambda vm: vm._change(),
    ],
    ids=["observable", "computed", "signal", "memo", "invalidate", "change"],
)
def test_r16_7_a_registration_inside_an_evaluation_frame_raises(register: Any) -> None:
    """R3.3, R16.7: every helper raises ``ReactiveWriteError`` inside an evaluation frame."""
    vm = _misuse_class()()

    def evaluate() -> None:
        scope = register(vm)
        if scope is not None and hasattr(scope, "__enter__"):
            with scope:
                pass

    with pytest.raises(ReactiveWriteError):
        run_frame(RecordingFrame(), evaluate, evaluation=True)
    _assert_nothing_registered(vm)


def test_r16_7_a_registration_inside_a_computed_leaves_an_error_node() -> None:
    """R3.3, R4.4: a getter that registers fails its node with ``ReactiveWriteError``."""

    class Inner(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="inner", **services())
            self._computed("bad")

        @property
        def bad(self) -> int:
            self._signal(1)
            return 1

    vm = Inner()
    activate(vm)
    with pytest.raises(ReactiveWriteError):
        _ = vm.bad


# ── R3.10 computeds before activation ────────────────────────────────────────


def test_r3_10_before_activation_a_computed_is_a_plain_getter_that_announces_nothing() -> None:
    """R3.10: each read calls the getter; a state write announces only the state."""
    hub = MessageHub()
    vm = Pair(hub)
    names = hub_names(hub)
    vm.calls = 0
    assert vm.label == "x1"
    assert vm.label == "x1"
    assert vm.calls == 2
    vm.write(a=3)
    assert names == ["pair.a"]
    assert not is_activated(vm)


def test_r3_10_the_caller_frame_records_the_plain_getter_reads_and_invalidate_reaches_it() -> None:
    """R3.10, R6.1: the getter's reads and the invalidation node belong to the caller's frame."""
    hub = MessageHub()
    inner = Pair(hub, "inner")
    frame = RecordingFrame()
    assert run_frame(frame, lambda: inner.label, evaluation=True) == "x1"
    assert [node.name for node in frame.sources] == ["label:invalidate", "b", "a"]
    inner._invalidate("label")
    assert frame.affected_count == 1
    inner.write(a=2)
    assert frame.affected_count == 2


def test_r3_10_an_activated_reader_follows_a_plain_getter_of_another_vm() -> None:
    """R3.10, R5.3: an outer computed tracks the reads of an unactivated inner getter."""
    hub = MessageHub()
    inner = Pair(hub, "inner")

    class Outer(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="outer", **services(hub))
            self._computed("shout")

        @property
        def shout(self) -> str:
            return inner.label.upper()

    outer = Outer()
    activate(outer)
    names = hub_names(hub)
    inner.write(a=4)
    assert names == ["inner.a", "outer.shout"]
    assert outer.shout == "X4"
    inner._invalidate("label")
    assert names == ["inner.a", "outer.shout"], "an equal value after invalidate is not announced"


def test_r16_8_a_plain_getter_read_during_its_own_evaluation_is_a_cycle() -> None:
    """R3.10, R16.8: before activation, a getter that reads itself raises ``ReactiveCycleError``."""

    class Loop(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="loop", **services())
            self._computed("again")

        @property
        def again(self) -> int:
            return self.again + 1

    vm = Loop()
    with pytest.raises(ReactiveCycleError, match=r"Loop\(loop\)\.again was read during its own"):
        _ = vm.again
    with pytest.raises(ReactiveCycleError):
        _ = vm.again


# ── R3.11 signals and memos ──────────────────────────────────────────────────


def test_r3_11_a_signal_read_is_tracked_an_assignment_is_one_write_and_peek_records_nothing() -> (
    None
):
    """R3.11, R5.5: ``value`` tracks, ``value =`` writes, ``peek()`` records nothing."""
    vm = ComponentVM(name="holder", **services())
    count = vm._signal(1)
    frame = RecordingFrame()
    run_frame(frame, lambda: count.value, evaluation=True)
    assert len(frame.sources) == 1
    peeking = RecordingFrame()
    assert run_frame(peeking, count.peek, evaluation=True) == 1
    assert peeking.sources == []
    count.value = 2
    assert count.peek() == 2
    assert frame.affected_count == 1
    count.value = 2
    assert frame.affected_count == 1, "an equal assignment is not accepted (R6.2)"
    custom = vm._signal(10, lambda x, y: x // 10 == y // 10)
    custom.value = 15
    assert custom.peek() == 10


def test_r3_11_a_memo_is_lazy_memoized_and_receives_its_previous_value() -> None:
    """R3.11: lazy; memoized; ``peek`` records nothing; ``invalidate`` dirties; first gets None."""
    hub = MessageHub()
    source = Source(hub)
    vm = ComponentVM(name="memo", **services(hub))
    previous: list[Any] = []

    def history(prior: list[int] | None) -> list[int]:
        previous.append(prior)
        return [*(prior or []), source.n]

    memo = vm._memo(history)
    assert previous == []
    assert memo.value == [1]
    assert memo.value == [1]
    assert previous == [None]
    source.set(n=2)
    assert previous == [None], "a memo that no eager node reads stays dirty until read (R6.4)"
    peeking = RecordingFrame()
    assert run_frame(peeking, memo.peek, evaluation=True) == [1, 2]
    assert peeking.sources == []
    assert previous == [None, [1]]
    memo.invalidate()
    assert len(previous) == 2
    assert memo.value == [1, 2, 2]
    assert previous == [None, [1], [1, 2]]
    frame = RecordingFrame()
    run_frame(frame, lambda: memo.value, evaluation=True)
    assert len(frame.sources) == 1


# ── R3.4, R5.6 after disposal ────────────────────────────────────────────────


def test_r3_4_a_registration_after_disposal_started_installs_nothing() -> None:
    """R3.4: no descriptor, no record entry; the writer ignores every call."""
    hub = MessageHub()

    class Late(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="late", **services(hub))

        @property
        def shown(self) -> int:
            return 1

    vm = Late()
    vm.dispose()
    names = hub_names(hub)
    write = vm._observable(x=1)
    write(x=2)
    write(anything=3)
    vm._computed("shown", "not even checked")
    assert "x" not in vars(Late)
    assert not isinstance(vars(Late)["shown"], _RegisteredAttribute)
    assert vm._reactive_state is None
    assert names == []


def test_r3_4_a_signal_or_memo_made_after_disposal_started_is_released() -> None:
    """R3.4, R5.6: a signal reads its initial value; a memo calls its function, unmemoized."""
    hub = MessageHub()
    source = Source(hub)
    vm = ComponentVM(name="late", **services(hub))
    vm.dispose()
    flag = vm._signal(1)
    calls: list[Any] = []

    def twice(previous: int | None) -> int:
        calls.append(previous)
        return source.n * 2

    memo = vm._memo(twice)
    flag.value = 5
    assert flag.value == 1
    assert flag.peek() == 1
    assert memo.value == 2
    assert memo.peek() == 2
    assert calls == [None, None]
    memo.invalidate()
    frame = RecordingFrame()
    run_frame(frame, lambda: (flag.value, memo.value), evaluation=True)
    assert [node.name for node in frame.sources] == ["n"], "only the source read is recorded"


def test_r3_6_signals_and_memos_made_before_disposal_keep_their_last_values() -> None:
    """R3.4, R5.6: after Disposed a write is ignored and a memo keeps its last value."""
    vm = ComponentVM(name="late", **services())
    flag = vm._signal(1)
    twice = vm._memo(lambda _previous: flag.value * 2)
    assert twice.value == 2
    vm.dispose()
    flag.value = 5
    assert flag.peek() == 1
    assert twice.value == 2


def test_r5_6_after_disposed_a_computed_read_returns_its_last_value_and_records_nothing() -> None:
    """R5.6: the memoized value, no edge; a never-evaluated computed calls its getter."""
    hub = MessageHub()
    source = Source(hub)
    vm = Pair(hub)
    activate(vm)
    assert vm.label == "x1"
    vm.dispose()
    vm.calls = 0
    frame = RecordingFrame()
    assert run_frame(frame, lambda: vm.label, evaluation=True) == "x1"
    assert frame.sources == []
    assert vm.calls == 0

    class Never(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="never", **services(hub))
            self._computed("value")

        @property
        def value(self) -> int:
            return source.n

    never = Never()
    never.dispose()
    reading = RecordingFrame()
    assert run_frame(reading, lambda: never.value, evaluation=True) == 1
    assert [node.name for node in reading.sources] == ["n"]


def test_r7_change_is_the_graph_change_scope() -> None:
    """R7: ``_change()`` opens the graph's change scope (a nested graph scope flattens into it)."""
    hub = MessageHub()
    vm = Pair(hub)
    activate(vm)
    names = hub_names(hub)
    with vm._change(), change():
        vm.write(a=2)
    assert names == ["pair.a", "pair.label"]


def test_r3_3_a_registration_on_a_library_class_instance_does_not_make_a_library_name() -> None:
    """R3.3: the descriptor installed on ``ComponentVM`` is no library name of a later subclass."""
    name = "registered_on_a_library_instance"
    try:
        direct = ComponentVM(name="direct", **services())
        direct._observable(**{name: 1})
        assert isinstance(vars(ComponentVM)[name], _RegisteredAttribute)

        class Later(ComponentVM):
            pass

        later: Any = Later(name="later", **services())
        later._observable(**{name: 2})
        assert getattr(later, name) == 2
        assert getattr(direct, name) == 1
    finally:
        delattr(ComponentVM, name)
