"""Development diagnostics (R19): the reports, the later task, the probe frame and ``explain``.

The prototype's ``diagnostics.test.ts`` and the R19 cases of its ``fix-r1``,
``fix-r2`` and attack tests, then each check in the cases where it must stay
silent. A report comes from a later task: the ``reports`` fixture installs a
virtual scheduler, and ``reports.advance()`` lets one task pass.
"""

from __future__ import annotations

import gc
import logging
import threading
import weakref
from collections.abc import Callable
from typing import Any

import pytest
from reactivex.scheduler import ImmediateScheduler, TimeoutScheduler
from reactivex.testing import TestScheduler

from tests.liveness import wait_event
from tests.unit.reactive.conftest import Reports
from tests.unit.reactive.keyed_support import Loads, settle
from tests.unit.reactive.native_support import Legacy, messages
from tests.unit.reactive.reaction_support import Host
from tests.unit.reactive.vm_support import Node, Source, node_of, services, state_of
from vmx._reactive import graph
from vmx._reactive.activation import activate
from vmx._reactive.development import set_development_diagnostics
from vmx._reactive.diagnostics import (
    explain,
    reset_reports,
    set_diagnostics_scheduler,
    set_report_sink,
)
from vmx._reactive.equality import structurally_equal
from vmx._reactive.read import read
from vmx.collections.observable_list import ObservableList
from vmx.components.component_vm import ComponentVM
from vmx.components.readonly_component_vm import ReadonlyComponentVMOf
from vmx.forwarding.component import ForwardingComponentVM
from vmx.services.message_hub import MessageHub


class Listing(ComponentVM):
    """The prototype's listing: ``total_text`` is stale without an invalidation."""

    wide: bool

    def __init__(self, hub: MessageHub | None = None) -> None:
        super().__init__(name="listing", **services(hub))
        self.set = self._observable(wide=False)
        self.items: list[str] = []
        self.runs = 0
        self._computed("total_text", "width_text")

    @property
    def total_text(self) -> str:
        self.runs += 1
        return f"{len(self.items)} items"

    @property
    def width_text(self) -> str:
        return "Narrow" if self.wide else "Widen"

    @property
    def width_hint(self) -> str:
        """Bound by a view, but not registered."""
        return "wide" if self.wide else "narrow"


STALE = "Listing.total_text changed without a tracked dependency"
UNPUBLISHED = (
    "Listing.width_hint reads reactive state but is not published; "
    'register it with _computed("width_hint")'
)


class Value(ComponentVM):
    """One computed ``value`` over a plain function, which a test replaces."""

    def __init__(self, fn: Callable[[], Any], hub: MessageHub | None = None) -> None:
        super().__init__(name="value", **services(hub))
        self.fn = fn
        self._computed("value")
        activate(self)

    @property
    def value(self) -> Any:
        return self.fn()


# ── R19.1 ────────────────────────────────────────────────────────────────────


def test_r19_1_a_computed_that_changed_without_a_tracked_dependency_is_reported_once(
    reports: Reports,
) -> None:
    """R19.1, R19.12: on a later task, never inside the read."""
    vm = Listing()
    activate(vm)
    reports.advance()
    reports.clear()
    assert vm.total_text == "0 items"
    runs = vm.runs
    vm.items.append("a")
    assert (vm.total_text, vm.total_text, vm.runs, reports) == ("0 items", "0 items", runs, [])
    reports.advance()
    # A second call confirms that the function gives the same value again.
    assert (reports, vm.runs) == ([STALE], runs + 2)
    assert vm.total_text == "0 items"
    reports.advance()
    assert (reports, vm.runs) == ([STALE], runs + 2)


@pytest.mark.parametrize(
    "make",
    [
        lambda: [1, [2, {"a": (3,)}]],
        lambda: lambda: None,
        lambda: {"label": "Share", "run": lambda: None},
        lambda: _tree(40),
        lambda: _back_reference(),
        lambda: iter([1]),
        lambda: {"ratio": float("nan")},
    ],
    ids=[
        "equal-items",
        "closure",
        "menu-entry",
        "deeper-than-32",
        "back-reference",
        "iterator",
        "nan",
    ],
)
def test_r19_1_a_fresh_value_with_the_same_structure_is_not_reported(
    reports: Reports, make: Callable[[], Any]
) -> None:
    """R19.1: MM1 and MM2 of the prototype, and values that the check cannot decide."""
    vm = Value(make)
    _ = vm.value
    reports.advance()
    assert reports == []


class _Box:
    children: list[Any]

    def __init__(self, **fields: Any) -> None:
        self.__dict__.update(fields)


def _tree(depth: int) -> _Box:
    box = _Box(leaf=object())
    for _ in range(depth):
        box = _Box(child=box)
    return box


def _back_reference() -> _Box:
    root = _Box(parent=None, children=[])
    root.children.append(_Box(parent=root, children=[]))
    return root


def test_r19_1_only_a_consumer_read_of_a_memoized_value_queues_a_check(reports: Reports) -> None:
    """R19.1: no read in a frame, no plain read and no failed computed."""
    plain = Listing()
    plain.items.append("a")
    _ = plain.total_text
    failing = Value(lambda: 1 // 0)
    with pytest.raises(ZeroDivisionError):
        _ = failing.value
    source = Value(lambda: 1)
    reader = Value(lambda: source.value)
    source.fn = lambda: 2
    reports.advance()
    assert reports == []
    _ = reader.value
    reports.advance()
    assert reports == []
    _ = source.value
    reports.advance()
    assert reports == ["Value.value changed without a tracked dependency"]


def test_r19_1_a_check_that_cannot_decide_reports_nothing(reports: Reports) -> None:
    """R19.1: the function raises, the value is dirty, the view-model is disposed."""
    raising = Value(lambda: 1)
    _ = raising.value
    raising.fn = lambda: 1 // 0
    changed = Listing()
    activate(changed)
    reports.advance()
    reports.clear()
    _ = changed.total_text
    changed.items.append("a")
    with changed._change():
        changed._invalidate("total_text")
        reports.advance()
    disposed, disposing = Value(lambda: 1), Value(lambda: 1)
    for vm in (disposed, disposing):
        _ = vm.value
        vm.fn = lambda: 2
    disposed.dispose()
    # A container that defers its disposal keeps its nodes for a while.
    disposing._reactive_disposal_started = True
    reports.advance()
    assert reports == []


def test_r19_1_an_equality_that_raises_is_not_reported_again(
    reports: Reports, caplog: pytest.LogCaptureFixture
) -> None:
    """R19.1: it counts as "not equal", and the structure decides."""

    def equals(_a: object, _b: object) -> bool:
        raise ValueError("incomparable")

    class Listed(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="listed", **services())
            self.items = [1]
            self._computed(value=equals)

        @property
        def value(self) -> list[int]:
            return list(self.items)

    vm = Listed()
    activate(vm)
    _ = vm.value
    reports.advance()
    assert reports == []
    _ = vm.value
    vm.items.append(2)
    reports.advance()
    assert reports == ["Listed.value changed without a tracked dependency"]
    assert caplog.records == []


def _function(value: int) -> Callable[[], int]:
    return lambda: value


@pytest.mark.parametrize(
    ("a", "b", "equal"),
    [
        (1, 1.0, False),
        ("a", "b", False),
        ((1, 2), (1, 2, 3), False),
        ([1, [2]], [1, [3]], False),
        ({"a": [1]}, {"a": [1]}, True),
        ({"a": [1]}, {"a": [2]}, False),
        ({"a": 1}, {"b": 1}, False),
        ({"a": 1}, {"a": 1, "b": 2}, False),
        ({1, 2}, {2, 1}, True),
        ({1, 2}, {1, 3}, False),
        ({1}, {1, 2}, False),
        (range(10**12), range(10**12), True),
        (_function(1), _function(2), True),
        (_function, len, False),
        (_function, _back_reference, False),
        (_Box(a=1), _Box(a=1), True),
        (_back_reference(), _back_reference(), True),
        (_Box(a=1), _Box(a=2), False),
        (_Box(a=1), _Box(b=1), False),
        (_Box(a=1).__repr__, _Box(a=1).__repr__, False),
        (Loads(["a"]).load, Loads(["a"]).load, True),
        (Loads(["a"]).load, Loads(["b"]).load, False),
        (object(), object(), False),
    ],
)
def test_r19_1_the_structural_equality(a: object, b: object, equal: bool) -> None:
    """R19.1: by type, items, keys, members, code and fields."""
    assert structurally_equal(a, b) is equal


def test_r19_1_the_structural_equality_at_its_depth_limit() -> None:
    """R19.1: 32 levels; a leaf at the limit still compares."""

    def nest(depth: int, leaf: object) -> object:
        for _ in range(depth):
            leaf = [leaf]
        return leaf

    assert structurally_equal(nest(32, 1), nest(32, 1))
    assert not structurally_equal(nest(32, 1), nest(32, 2))
    assert not structurally_equal(nest(32, [1]), nest(32, [1]))


def test_r19_1_the_equality_of_the_node_decides_before_the_structure(reports: Reports) -> None:
    """R19.1: a computed whose equality ignores a difference is not stale."""

    class Rounded(ComponentVM):
        raw = 1.1

        @property
        def value(self) -> float:
            return self.raw

    vm = Rounded(name="rounded", **services())
    vm._computed(value=lambda a, b: round(a) == round(b))
    activate(vm)
    _ = vm.value
    vm.raw = 1.2
    reports.advance()
    assert reports == []


# ── The probe frame ──────────────────────────────────────────────────────────


def test_a_probe_changes_no_node_no_command_and_no_tree(
    reports: Reports, native_tracking: None, tracked_predicates: None
) -> None:
    """R19.1, R19.2: what the getter reads stays as it is, and no edge is installed."""
    hub = MessageHub()
    source = Source(hub)
    built: list[str] = []

    def children(node: Node) -> list[Node]:
        built.append(node.name)
        return []

    root = Node(hub, source, "root", children)
    items: Any = ObservableList()
    legacy = Legacy(hub)
    runs: list[int] = []

    class Panel(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="panel", **services(hub))
            self.memo = self._memo(self._count)
            self.command = self._relay_command(lambda: None, lambda: source.n > 0)

        def _count(self, _previous: object) -> int:
            runs.append(1)
            return source.n

        @property
        def everything(self) -> object:
            return (
                self.memo.value,
                self.memo.value,
                self.command.can_execute(),
                source.status,
                items.count,
                read(legacy, "count"),
                root.children,
            )

    vm = Panel()
    activate(vm)
    memo = vm.memo._node
    frame = vm.command._tracking.frame()
    assert frame is not None
    version = memo.version
    reports.advance()
    assert [report.split(" reads ")[0] for report in reports] == ["Panel.everything"]
    # The memo ran once for the probe and keeps nothing of it.
    assert (runs, memo.evaluated, memo.version, memo.sources) == ([1], False, version, [])
    assert (frame.sources, vm.command._tracking._node) == ([], None)
    assert (state_of(source).natives, items._native_nodes) == (None, None)
    assert legacy._reactive_state is None
    assert node_of(source, "n").observers == {}
    assert (built, root.is_children_materialized) == ([], False)
    evaluations = len(runs)
    source.set(n=2)
    assert len(runs) == evaluations


def test_a_probe_gives_a_getter_the_value_of_each_node_it_reads(reports: Reports) -> None:
    """R19.1: a clean node, a dirty one, a disposed one, a failed one and a cycle."""
    source = Source(MessageHub())
    vm = Host()
    dirty = vm._memo(lambda previous: (previous or 0) + source.n)
    failed = vm._memo(lambda _previous: 1 // source.n)
    assert dirty.value == source.n
    loop: Any = vm._memo(lambda _previous: loop.value)
    gone = Host()
    clean = gone._memo(lambda _previous: 7)
    never = gone._memo(lambda _previous: 8)
    assert clean.value == 7
    gone.dispose()
    stale = Host()
    last = stale._memo(lambda _previous: source.n)
    assert last.value == 1
    source.set(n=0)
    stale.dispose()
    probed = graph.probe(lambda: (clean.value, never.value, dirty.value, dirty.peek(), last.value))
    assert probed.result == (7, 8, 1, 1, 1)
    assert dirty._node in probed.reads
    assert node_of(source, "n") not in probed.reads
    assert graph.probe(lambda: failed.value).result is None
    assert graph.probe(lambda: loop.value).result is None
    assert graph.probe(lambda: vm.set(n=1)).result is None
    assert (vm.n, graph.is_probing()) == (0, False)


def test_an_activation_inside_a_probe_belongs_to_the_graph(reports: Reports) -> None:
    """R4.2 b: a getter that subscribes activates its source, whose baseline memoizes."""
    host = Host()
    memo = host._memo(lambda _previous: host.n)

    class Other(ComponentVM):
        @property
        def value(self) -> int:
            return memo.value

    other = Other(name="other", **services())
    other._computed("value")
    assert graph.probe(lambda: other.property_changed.subscribe(lambda _name: None)).result
    assert memo._node.evaluated
    assert node_of(other, "value").sources[1:] == [memo._node]


# ── R19.2 ────────────────────────────────────────────────────────────────────


def test_r19_2_an_unpublished_getter_is_reported_once_after_the_activation(
    reports: Reports,
) -> None:
    """R19.2: with the class that declares it; a registered one is not."""

    class Wider(Listing):
        @property
        def label(self) -> str:
            return f"{self.width_text}!"

        @property
        def _private(self) -> bool:
            return self.wide

        @property
        def plain(self) -> int:
            return len(self.items)

        @property
        def failing(self) -> int:
            raise ValueError(str(self.wide))

    vm = Wider()
    activate(vm)
    assert reports == []
    reports.advance()
    unpublished = "reads reactive state but is not published; register it with"
    assert reports == [
        f'Wider.label {unpublished} _computed("label")',
        f'Wider.failing {unpublished} _computed("failing")',
        UNPUBLISHED,
    ]
    evaluations = vm.runs
    vm.set(wide=True)
    assert vm.runs == evaluations
    reports.activate(Listing())
    gone = Counted()
    activate(gone)
    gone._reactive_disposal_started = True
    reports.advance()
    assert (len(reports), Counted.calls) == (3, 0)
    reports.activate(Counted())
    reports.activate(Counted())
    reports.advance()
    reports.activate(Counted())
    reports.advance()
    assert (len(reports), Counted.calls) == (4, 1)


class Counted(Host):
    """A getter that counts its calls."""

    calls = 0

    @property
    def twice(self) -> int:
        Counted.calls += 1
        return 2 * self.n


def test_r19_2_a_getter_that_a_subclass_replaced_is_not_called(reports: Reports) -> None:
    """R19.2: it is no getter of that view-model."""

    class Fixed(Listing):
        @property
        def width_hint(self) -> str:
            return "fixed"

    reports.activate(Fixed())
    reports.advance()
    assert reports == []


def test_r19_2_a_getter_over_a_read_only_model_is_not_reported(
    reports: Reports, native_tracking: None
) -> None:
    """R15.1: its reference never changes."""

    class Song(ReadonlyComponentVMOf[str]):
        @property
        def title(self) -> str:
            return f"{self.model} {self.modeled_hint}"

        @property
        def ready(self) -> bool:
            return self.is_constructed

    song = Song(name="song", model="Blue", modeled_hinter=str.upper, **services())
    activate(song)
    reports.advance()
    assert [report.split(" reads ")[0] for report in reports] == ["Song.ready"]


def test_r19_2_no_getter_runs_without_native_tracking_and_registered_state(
    reports: Reports, native_tracking_off: None
) -> None:
    """Proposal §7.1: a view-model that registers nothing behaves as before."""
    calls: list[int] = []

    class Plain(ComponentVM):
        @property
        def value(self) -> int:
            calls.append(1)
            return 1

    vm = Plain(name="plain", **services())
    vm.construct()
    reports.advance()
    assert (calls, reports) == ([], [])


# ── R19.3 and R19.4 ──────────────────────────────────────────────────────────


@pytest.mark.parametrize("tracking", ["native_tracking", "native_tracking_off"])
def test_r19_3_a_hand_written_notification_of_a_registered_name_is_reported_once(
    reports: Reports, tracking: str, request: pytest.FixtureRequest
) -> None:
    """R19.3: not the graph's own, and not one of another name."""
    request.getfixturevalue(tracking)
    vm = Listing()
    activate(vm)
    vm.set(wide=True)
    vm._notify_property_changed("other")
    assert reports == []
    vm._notify_property_changed("width_text")
    vm._notify_property_changed("width_text")
    vm._raise_property_changed("wide")
    assert reports == [
        "Listing.width_text: hand-written _notify_property_changed of a registered name; delete it",
        "Listing.wide: hand-written _raise_property_changed of a registered name; delete it",
    ]


def test_r19_3_a_decorator_is_reported_under_its_own_class(
    reports: Reports, native_tracking: None
) -> None:
    """R3.8: the wrapped view-model may notify a name that only the decorator registered."""

    class Framed(ForwardingComponentVM[Any]):
        title: str

        def __init__(self, inner: Any) -> None:
            super().__init__(inner)
            self.set = self._observable(title="a")

    inner = Host()
    framed = Framed(inner)
    framed.set(title="b")
    inner._notify_property_changed("title")
    assert reports == []
    framed._notify_property_changed("title")
    assert reports == [
        "Framed.title: hand-written _notify_property_changed of a registered name; delete it"
    ]


def test_r19_4_explain_lists_what_the_last_evaluation_read(native_tracking: None) -> None:
    """R19.4: in read order, without the invalidation node."""
    vm = Listing()
    assert explain(vm, "width_text") == ()
    activate(vm)
    [entry] = explain(vm, "width_text")
    assert (entry.owner is vm, entry.name, tuple(entry)) == (True, "wide", (vm, "wide"))
    assert (explain(vm, "total_text"), explain(vm, "wide"), explain(vm, "other")) == ((), (), ())
    items: ObservableList[int] = ObservableList()
    reader = Value(lambda: (vm.is_constructed, len(items)))
    owners = [(entry.owner, entry.name) for entry in explain(reader, "value")]
    assert owners == [(vm, "is_constructed"), (node_of(reader, "value").sources[2], "count")]


# ── R19.6 and R19.7 ──────────────────────────────────────────────────────────


def test_r19_6_a_predicate_that_writes_reads_false_and_is_reported_once(
    reports: Reports, tracked_predicates: None
) -> None:
    """R19.6, R10.4: the state is unchanged; a cycle is another kind."""
    vm = Host()

    def write() -> bool:
        vm.set(n=5)
        return True

    async def run() -> None: ...

    commands: list[Any] = [
        vm._relay_command(lambda: None, write),
        vm._async_relay_command(run, write),
        vm._relay_command_of(lambda _value: None, lambda _value: write()),
    ]
    for command in commands * 2:
        assert command.can_execute(None) is False
    assert (vm.n, reports) == (0, [])
    reports.advance()
    [report] = reports
    assert report.startswith("Host: a command predicate raised ReactiveWriteError (A write inside")
    assert report.endswith("; it reads as false")
    loop: Any = vm._memo(lambda _previous: loop.value)
    cyclic = vm._relay_command(lambda: None, lambda: bool(loop.value))
    failing = vm._relay_command(lambda: None, lambda: bool(1 // 0))
    assert (cyclic.can_execute(), failing.can_execute()) == (False, False)
    reports.advance()
    assert len(reports) == 2
    assert "ReactiveCycleError" in reports[1]


UNANNOUNCED = (
    "Settings: registered state changed while the view-model was not activated, so its computeds "
    "(unit_label) were not announced; construct, bind, own or contain it, or call activate()"
)


class Settings(ComponentVM):
    unit: str

    def __init__(self) -> None:
        super().__init__(name="settings", **services())
        self.set = self._observable(unit="ms")
        self.scale = self._signal(1)
        self._computed("unit_label")

    @property
    def unit_label(self) -> str:
        return f"{self.scale.value} {self.unit}"


@pytest.mark.parametrize(
    "write",
    [
        lambda vm: vm.set(unit="s"),
        lambda vm: setattr(vm.scale, "value", 2),
        lambda vm: vm._invalidate("unit_label"),
    ],
    ids=["state", "signal", "invalidate"],
)
def test_r19_7_a_write_before_the_activation_is_reported_once(
    reports: Reports, write: Callable[[Settings], None]
) -> None:
    """R19.7, R4.5: X6b of the prototype; the report waits one task."""
    vm = Settings()
    write(vm)
    write(vm)
    assert reports == []
    reports.advance()
    write(vm)
    other = Settings()
    write(other)
    reports.advance()
    assert reports == [UNANNOUNCED]


def test_r19_7_a_view_model_that_is_activated_or_disposed_in_time_is_not_reported(
    reports: Reports,
) -> None:
    """R19.7: nor a write that changed nothing, nor a view-model without a computed."""
    constructed, disposed, same = Settings(), Settings(), Settings()
    constructed.set(unit="s")
    constructed.construct()
    disposed.set(unit="s")
    disposed.dispose()
    same.set(unit="ms")
    host = Host()
    host.set(n=1)
    reports.advance()
    assert reports == []


# ── R19.8 to R19.10 ──────────────────────────────────────────────────────────


class _Page:
    def __init__(self, page: int) -> None:
        self.page = page


@pytest.mark.parametrize("custom", [False, True])
async def test_r19_8_a_reload_with_an_equal_key_is_reported_once(
    reports: Reports, native_tracking: None, custom: bool
) -> None:
    """R19.8: the prototype's object key, and KD4 with an equality of its own."""

    class Paged(ComponentVM):
        page: int
        viewers: int

        def __init__(self) -> None:
            super().__init__(name="paged", **services())
            self.set = self._observable(page=1, viewers=1)
            self.loads = Loads()
            self._keyed_resource(
                key=lambda: _Page(self.page),
                enabled=lambda: self.viewers > 0,
                load=self.loads.load,
                equals=(lambda a, b: a is b) if custom else None,
                auto_load=True,
            )

    vm = Paged()
    vm.construct()
    await settle()
    vm.set(page=2)
    await settle()
    assert reports == []
    for viewers in (2, 0, 3):
        vm.set(viewers=viewers)
        await settle()
    assert [key.page for key in vm.loads.keys] == [1, 2, 2, 2]
    [report] = reports
    assert report.startswith(
        "Paged: a keyed resource reloaded with a key that is structurally equal to the key of its "
        "last load, because "
    )
    assert ("its equals reported a difference" in report) is custom


async def test_r19_8_a_load_that_another_rule_starts_too_is_not_reported(
    reports: Reports, native_tracking: None
) -> None:
    """R19.8: only a key difference; a first load, a mark and a retry have other causes."""
    vm = Host()
    loads = Loads()
    vm._keyed_resource(
        key=lambda: _Page(vm.n),
        enabled=lambda: vm.other >= 0,
        load=loads.load,
        auto_load=True,
    )
    vm.construct()
    await settle()
    vm.set(other=-1)  # It cancels the load: outdated.
    vm.set(other=0)
    await settle()
    await loads.fail()
    vm.set(other=-1)
    vm.set(other=0)
    await settle()
    assert (len(loads.keys), reports) == (3, [])


def test_r19_9_a_late_state_registration_is_reported_once_per_class(
    reports: Reports,
) -> None:
    """R3.13: the computed is announced once."""

    class Late(ComponentVM):
        extra: int
        more: int

        def __init__(self) -> None:
            super().__init__(name="late", **services(hub))
            self._computed("label")

        @property
        def label(self) -> str:
            return f"extra={getattr(self, 'extra', None)}"

        def _on_construct(self) -> None:
            self._observable(extra=5, more=6)

    hub = MessageHub()
    log = messages(hub, "late")
    vm = Late()
    vm.construct()
    assert (vm.label, log.count("late.label")) == ("extra=5", 1)
    later = Late()
    later.construct()
    assert reports == [
        "Late: state extra, more registered after activation; readers in other view-models that "
        "read it before are not refreshed. Register state in the constructor"
    ]


def test_r12_3_an_awaitable_effect_is_refused_and_not_reported(
    reports: Reports, native_tracking: None
) -> None:
    """R19.10 has no Python case."""

    async def run() -> None: ...

    vm = Host()
    vm.construct()
    with pytest.raises(RuntimeError, match="awaitable"):
        vm._effect(run)  # type: ignore[arg-type]
    reports.advance()
    assert reports == []


def _writes(vm: Host) -> bool:
    """A predicate that writes."""
    vm.set(n=1)
    return True


# ── R19.12 ───────────────────────────────────────────────────────────────────


def test_r19_12_a_sink_that_raises_changes_nothing(reports: Reports) -> None:
    """R19.12: the second report still comes."""

    def sink(report: str) -> None:
        reports.append(report)
        raise ValueError("sink")

    set_report_sink(sink)
    vm = Listing()
    vm.construct()
    vm._notify_property_changed("wide")
    vm._notify_property_changed("width_text")
    assert (len(reports), vm.wide) == (2, False)


def test_r19_12_without_a_sink_a_report_goes_to_the_logger(
    reports: Reports, caplog: pytest.LogCaptureFixture
) -> None:
    """R19.12, §4.4."""
    set_report_sink(None)
    Listing()._notify_property_changed("wide")
    [record] = caplog.records
    assert (record.name, record.levelno) == ("vmx.reactive", logging.WARNING)
    assert record.getMessage().startswith("Listing.wide: hand-written")


def test_r19_12_after_a_reset_the_same_misuse_is_reported_again(reports: Reports) -> None:
    """R19.12."""
    vm = Listing()
    vm._notify_property_changed("wide")
    reset_reports()
    vm._notify_property_changed("wide")
    assert len(reports) == 2


def test_r19_12_a_sink_may_write_state_also_for_a_report_from_a_frame(
    reports: Reports, tracked_predicates: None
) -> None:
    """R16.7: a report made inside an evaluation frame reaches the sink on the later task."""
    vm = Host()
    set_report_sink(lambda _report: vm.set(other=vm.other + 1))
    command = vm._relay_command(lambda: None, lambda: _writes(vm))
    assert (command.can_execute(), vm.other) == (False, 0)
    reports.advance()
    assert vm.other == 1


def test_r19_12_by_default_the_later_task_waits_on_a_timer(
    reports: Reports, monkeypatch: pytest.MonkeyPatch
) -> None:
    """ADR-0480: ``TimeoutScheduler`` after 100 ms."""
    scheduled: list[tuple[object, float]] = []
    monkeypatch.setattr(
        TimeoutScheduler,
        "schedule_relative",
        lambda self, due, action, state=None: scheduled.append((self, due)),
    )
    set_diagnostics_scheduler(None)
    reports.activate(Listing())
    assert scheduled == [(TimeoutScheduler(), 0.1)]


def test_r19_12_the_default_later_task_runs_on_a_timer_thread(reports: Reports) -> None:
    """ADR-0480: the check reads the view-model beside its own thread."""
    done = threading.Event()
    threads: list[str] = []

    def sink(report: str) -> None:
        reports.append(report)
        threads.append(threading.current_thread().name)
        done.set()

    set_report_sink(sink)
    set_diagnostics_scheduler(None)
    vm = Settings()
    vm.set(unit="s")
    assert wait_event(done)
    assert reports == [UNANNOUNCED]
    assert threads != [threading.current_thread().name]


def test_r19_12_one_later_task_makes_every_check_that_waits(reports: Reports) -> None:
    """R19.12: a replaced scheduler does not hold the checks back."""
    calls: list[int] = []

    class Counting(TestScheduler):
        def schedule(self, action: Any, state: Any = None) -> Any:
            calls.append(1)
            return super().schedule(action, state)

    set_diagnostics_scheduler(Counting())
    first, second = Listing(), Settings()
    activate(first)
    second.set(unit="s")
    assert len(calls) == 1
    set_diagnostics_scheduler(reports.scheduler)
    reports.activate(Listing())
    reports.advance()
    assert reports == [UNPUBLISHED, UNANNOUNCED]


def test_r19_12_a_scheduler_that_fails_or_runs_at_once_changes_nothing(
    reports: Reports, tracked_predicates: None
) -> None:
    """R19.12: the checks wait for the next task."""

    class Broken(TestScheduler):
        def schedule(self, action: Any, state: Any = None) -> Any:
            raise RuntimeError("closed")

    vm = Listing()
    set_diagnostics_scheduler(Broken())
    activate(vm)
    set_diagnostics_scheduler(ImmediateScheduler())
    host = Host()
    command = host._relay_command(lambda: None, lambda: _writes(host))
    assert command.can_execute() is False
    assert reports == []
    host._relay_command(lambda: None, lambda: True)
    reports.activate(Listing())
    assert [report.split(" ")[0] for report in reports] == ["Host:", "Listing.width_hint"]


def test_r19_12_a_failed_schedule_is_made_again(reports: Reports) -> None:
    """R19.12: the next check schedules a task on the same scheduler."""

    class Once(TestScheduler):
        failed = False

        def schedule(self, action: Any, state: Any = None) -> Any:
            if not self.failed:
                self.failed = True
                raise RuntimeError("busy")
            return super().schedule(action, state)

    scheduler = Once()
    set_diagnostics_scheduler(scheduler)
    reports.activate(Listing())
    reports.activate(Listing())
    scheduler.advance_by(1)
    assert reports == [UNPUBLISHED]


def test_r19_12_what_a_sink_reads_is_no_dependency(reports: Reports, native_tracking: None) -> None:
    """R19.12: also of the effect whose misuse it reports."""
    vm, other = Listing(), Host()
    read: list[int] = []
    set_report_sink(lambda _report: read.append(other.n))
    runs: list[int] = []

    def run() -> None:
        runs.append(1)
        vm._notify_property_changed("wide")

    vm._effect(run)
    vm.construct()
    other.set(n=1)
    assert (len(runs), read) == (1, [0])


def test_r19_12_a_waiting_check_keeps_nothing_alive(reports: Reports) -> None:
    """R17.2: and a disposed view-model is not checked."""
    vm = Listing()
    activate(vm)
    _ = vm.total_text
    settings = Settings()
    settings.set(unit="s")
    refs: list[weakref.ref[Any]] = [weakref.ref(vm), weakref.ref(settings)]
    del vm, settings
    gc.collect()
    assert [ref() for ref in refs] == [None, None]
    gone = Listing()
    activate(gone)
    gone.dispose()
    reports.advance()
    assert reports == []


# ── R19.11 and R19.13 ────────────────────────────────────────────────────────


#: The view-models of :func:`_misuse`: a waiting check keeps none alive.
_KEPT: list[ComponentVM] = []


def _misuse(hub: MessageHub) -> tuple[list[str], list[object]]:
    """Every misuse of a synchronous script: the hub messages and the values."""
    log = messages(hub, "listing", "settings", "host")
    listing, settings, host = Listing(hub), Settings(), Host(hub)
    settings.set(unit="s")
    listing.construct()
    values: list[object] = [listing.total_text]
    listing.items.append("a")
    values.append(listing.total_text)
    listing._notify_property_changed("width_text")
    command = host._relay_command(lambda: None, lambda: _writes(host))
    values.extend([command.can_execute(), host.n, settings.unit_label])
    host.construct()
    host._observable(late=1)
    _KEPT.extend((listing, settings, host))
    return log, values


def test_r19_13_the_same_misuses_with_the_diagnostics_off_report_nothing(
    reports: Reports, native_tracking: None, tracked_predicates: None
) -> None:
    """R19.13: and the values and the messages are the same."""
    on = _misuse(MessageHub())
    reports.advance()
    assert len(reports) == 6
    reports.clear()
    reset_reports()
    set_development_diagnostics(False)
    off = _misuse(MessageHub())
    reports.advance()
    assert reports == []
    assert on == off


def test_r19_13_a_switch_that_turns_off_silences_what_waits(
    reports: Reports, tracked_predicates: None
) -> None:
    """R19.11: a check reads the switch when it runs."""
    _misuse(MessageHub())
    vm = Listing()
    activate(vm)
    _ = vm.total_text
    immediate, runs = len(reports), vm.runs
    set_development_diagnostics(False)
    reports.advance()
    assert (len(reports), vm.runs) == (immediate, runs)


def test_r19_11_without_the_override_the_hub_of_the_view_model_decides(reports: Reports) -> None:
    """R19.11, ADR-0256."""
    set_development_diagnostics(None)
    _misuse(MessageHub(development_diagnostics=False))
    reports.advance()
    assert reports == []
    vm = Listing(MessageHub(development_diagnostics=True))
    vm.construct()
    reports.advance()
    assert reports == [UNPUBLISHED]
