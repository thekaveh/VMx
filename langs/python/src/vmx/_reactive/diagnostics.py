"""Development diagnostics of registered reactive state (proposal phase 8: R19).

The report sink with its "once" memory, the later task on the diagnostics
scheduler, the checks and :func:`explain`: R19.1 (staleness), R19.2 (unpublished
getters), R19.3 (hand-written notification), R19.4 (``explain``), R19.6 (errors in
predicates), R19.7 (writes to a view-model that is not activated), R19.8 (equal
keys), R19.9 (late state) and R19.12 (reports and later tasks). The switch and its
override are ``vmx._reactive.development``; every report and every check reads it
for the view-model concerned. The bound of R19.5 is the drain's. R19.10 has no
Python case: an effect that returns an awaitable is refused (R12.3).

A diagnostic changes no value and no announcement. A check that calls user code
runs on the later task, in a probe frame (``graph.probe``), which installs no edge
and changes no node. Any other effect of a getter happens again, because the check
calls it again.

``_lock`` is a leaf lock: no user code runs while it is held.
"""

from __future__ import annotations

import logging
import threading
import weakref
from collections.abc import Callable
from typing import TYPE_CHECKING, Any, NamedTuple

from reactivex.scheduler import TimeoutScheduler

from vmx._reactive import development, graph, native
from vmx._reactive.equality import structurally_equal
from vmx._reactive.registration import (
    VMState,
    _ComputedEntry,
    _disposal_started,
    _library_names,
    _unwrap,
    hub_diagnostics,
)

if TYPE_CHECKING:
    from reactivex.abc import SchedulerBase

    from vmx._reactive.graph import DerivedNode, ReactiveNode
    from vmx.components.base import ComponentVMBase

#: Receives the reports while no sink is set (§4.4).
_logger = logging.getLogger("vmx.reactive")

#: How long a later task waits on the default scheduler, a timer thread (ADR-0480). With no
#: delay a check could run between two statements of the caller and report correct code.
DEFAULT_DELAY = 0.1

_lock = threading.Lock()


class _Waiting:
    """What the next later task does. It keeps no node and no view-model alive (R17.2)."""

    __slots__ = ("inactive", "reports", "stale", "unpublished")

    def __init__(self) -> None:
        #: The computeds to check, by index: at most one check per node (R19.1).
        self.stale: weakref.WeakValueDictionary[int, DerivedNode] = weakref.WeakValueDictionary()
        #: The view-models to check, by the index of their first computed (R19.7).
        self.inactive: weakref.WeakValueDictionary[int, VMState] = weakref.WeakValueDictionary()
        #: The view-models whose getters are probed, by the ``id`` that the entry outlives (R19.2).
        self.unpublished: weakref.WeakValueDictionary[int, ComponentVMBase] = (
            weakref.WeakValueDictionary()
        )
        #: The reports that were made inside an evaluation frame.
        self.reports: list[str] = []


class _State:
    __slots__ = ("reported", "scheduled", "scheduler", "sink", "waiting")

    def __init__(self) -> None:
        self.sink: Callable[[str], None] | None = None
        self.scheduler: SchedulerBase | None = None
        #: The reports made, per class: kind and name (R19.12).
        self.reported: weakref.WeakKeyDictionary[type, set[tuple[str, str]]] = (
            weakref.WeakKeyDictionary()
        )
        self.waiting = _Waiting()
        self.scheduled = False


_state = _State()


# ── The settings (R19.12) ────────────────────────────────────────────────────


def set_report_sink(sink: Callable[[str], None] | None) -> None:
    """Pass every report to *sink*; ``None`` restores the default, the ``vmx.reactive`` logger.

    An ``Exception`` of the sink is ignored. A report made inside an evaluation
    frame reaches it on the later task, so it may write state.
    """
    _state.sink = sink


def reset_reports() -> None:
    """Forget which reports were made, so each can be made again."""
    with _lock:
        _state.reported.clear()


def set_diagnostics_scheduler(scheduler: SchedulerBase | None) -> None:
    """Run the later tasks as zero-delay actions of *scheduler*.

    ``None`` restores the default, ``TimeoutScheduler()`` after
    :data:`DEFAULT_DELAY`. The checks that wait stay, and the next one schedules
    a task on the new scheduler, also when the replaced one never runs its task.
    """
    with _lock:
        _state.scheduler = scheduler
        _state.scheduled = False


# ── Reports (R19.12) ─────────────────────────────────────────────────────────


def _is_on(vm: ComponentVMBase) -> bool:
    """The switch of *vm* (R19.11, R19.13)."""
    override = development._override
    return hub_diagnostics(vm._ownership_identity) if override is None else override


def _is_reported(cls: type, kind: str, name: str = "") -> bool:
    with _lock:
        return (kind, name) in _state.reported.get(cls, ())


def _report_once(
    vm: ComponentVMBase, kind: str, name: str, message: Callable[[], str], cls: type | None = None
) -> None:
    """Report *message* once per *kind*, class and *name*, while the switch of *vm* is on."""
    if not _is_on(vm):
        return
    with _lock:
        reported = _state.reported.setdefault(cls or type(vm), set())
        if (kind, name) in reported:
            return
        reported.add((kind, name))
    text = message()
    if graph.in_evaluation():
        # The sink may write, which this frame would refuse.
        with _lock:
            _state.waiting.reports.append(text)
        _schedule()
    else:
        _send(text)


def _send(text: str) -> None:
    sink = _state.sink
    try:
        graph.untracked(lambda: _logger.warning("%s", text) if sink is None else sink(text))
    except Exception:
        pass


# ── The later task (R19.12) ──────────────────────────────────────────────────


def _schedule() -> None:
    """Schedule the later task for what waits, unless one is scheduled."""
    with _lock:
        if _state.scheduled:
            return
        _state.scheduled = True
        scheduler = _state.scheduler

    def run(_scheduler: SchedulerBase, _action_state: object = None) -> None:
        _run_waiting()

    try:
        if scheduler is None:
            TimeoutScheduler().schedule_relative(DEFAULT_DELAY, run)
        else:
            scheduler.schedule(run)
    except Exception:
        with _lock:
            _state.scheduled = False


def _run_waiting() -> None:
    """The later task: the reports and the checks that wait, each for the switch at this time.

    It takes the drain first, so no check runs during a write, a scope or a
    settle of another thread (R18.1). When that wait is refused, the drainer runs
    the checks (R18.2).
    """
    graph.run_on_drainer("the development checks", _run_checks)


def _run_checks() -> None:
    with _lock:
        _state.scheduled = False
        if graph.in_evaluation():
            # A scheduler that runs its actions at once runs this one inside a frame.
            return
        waiting, _state.waiting = _state.waiting, _Waiting()
    for text in waiting.reports:
        if development._override is not False:
            _send(text)
    for vm in list(waiting.unpublished.values()):
        _isolated(_check_getters, vm)
    for node in list(waiting.stale.values()):
        _isolated(_check_staleness, node)
    for state in list(waiting.inactive.values()):
        _isolated(_check_activation, state)


def _isolated(check: Callable[[Any], None], subject: object) -> None:
    try:
        check(subject)
    except Exception:
        pass


# ── R19.1 Staleness ──────────────────────────────────────────────────────────


def note_read(state: VMState, node: DerivedNode) -> None:
    """A consumer read of the registered computed *node* returned; queue one check of it.

    The caller read the switch, and no frame and no settle made the read.
    """
    if _is_reported(type(state.vm), "stale", node.name):
        return
    with _lock:
        _state.waiting.stale.setdefault(node.index, node)
    _schedule()


def _check_staleness(node: DerivedNode) -> None:
    state = node.owner
    assert isinstance(state, VMState)
    vm = state.vm
    if not _is_on(vm) or _disposal_started(vm) or not graph.is_memoized(node):
        return
    memoized = node.value

    def same(a: object, b: object) -> bool:
        try:
            if node.equals(a, b):
                return True
        except Exception:
            pass  # A raising equality is not reported here again.
        return structurally_equal(a, b)

    def changed() -> bool:
        fresh = node.compute(memoized)
        # A value that no other one equals, such as an iterator or a NaN, tells nothing: the
        # function has to give one value twice.
        return not same(memoized, fresh) and same(fresh, node.compute(memoized))

    if graph.probe(changed).result is True:
        _report_once(
            vm,
            "stale",
            node.name,
            lambda: f"{type(vm).__name__}.{node.name} changed without a tracked dependency",
        )


# ── R19.2 Unpublished getters ────────────────────────────────────────────────


def note_activation(vm: ComponentVMBase) -> None:
    """*vm* was activated (R4.1 step 5): probe its getters on the later task.

    Without registered state and with native tracking off, no getter of a
    view-model reads a node, so none is called.
    """
    if (native.active or vm._reactive_state is not None) and _is_on(vm):
        with _lock:
            _state.waiting.unpublished[id(vm)] = vm
        _schedule()


def _check_getters(vm: ComponentVMBase) -> None:
    """Probe each public getter of *vm* that is neither registered nor a VMx name."""
    state = vm._reactive_state
    seen: set[str] = set() if state is None else set(state.entries)
    seen.update(_library_names(type(vm)))
    for cls in type(vm).__mro__:
        for name, attribute in list(vars(cls).items()):
            getter = getattr(_unwrap(attribute), "fget", None)
            if getter is not None and name not in seen and not name.startswith("_"):
                _check_getter(vm, cls, name, getter)
            seen.add(name)  # A getter that a subclass replaced is not of this view-model.


def _check_getter(
    vm: ComponentVMBase, cls: type, name: str, getter: Callable[[Any], object]
) -> None:
    if _is_reported(cls, "unpublished", name) or not _is_on(vm) or _disposal_started(vm):
        return
    if all(node.constant for node in graph.probe(lambda: getter(vm)).reads):
        return
    _report_once(
        vm,
        "unpublished",
        name,
        lambda: (
            f"{cls.__name__}.{name} reads reactive state but is not published; "
            f'register it with _computed("{name}")'
        ),
        cls,
    )


# ── R19.3 Hand-written notification ──────────────────────────────────────────


def note_send(vm: ComponentVMBase, name: str, helper: str) -> None:
    """*helper* sends *name* on *vm*: a registered name that the graph did not announce."""
    source = native.source_of(vm, name)
    state = source._reactive_state
    if state is not None and name in state.entries and not native.is_graph_emission(vm, name):
        _report_once(
            source,
            "send",
            name,
            lambda: (
                f"{type(source).__name__}.{name}: hand-written {helper} of a registered name; "
                "delete it"
            ),
        )


# ── R19.4 explain ────────────────────────────────────────────────────────────


class ExplainEntry(NamedTuple):
    """One node that the last evaluation of a computed read (R19.4)."""

    #: The view-model that owns the node. For a node that no view-model owns, such as a property
    #: of a collection, the node itself.
    owner: object
    name: str


def explain(vm: ComponentVMBase, name: str) -> tuple[ExplainEntry, ...]:
    """The nodes that the last evaluation of the registered computed *name* read (R19.4).

    They are in read order, without the invalidation node. Empty for any other
    name, and before the activation. It evaluates and records nothing.
    """
    state = vm._reactive_state
    entry = None if state is None else state.entries.get(name)
    if not isinstance(entry, _ComputedEntry):
        return ()
    return tuple(
        ExplainEntry(_owner_of(source), source.name)
        for source in entry.node.sources
        if source.kind != "invalidation"
    )


def _owner_of(node: ReactiveNode) -> object:
    owner = node.owner
    if isinstance(owner, VMState):
        return owner.vm
    source = getattr(owner, "source", None)
    return node if source is None else source


# ── R19.6 Reactive errors in predicates ──────────────────────────────────────


def note_predicate_error(vm: ComponentVMBase, error: Exception) -> None:
    """A helper's predicate raised *error*, a write or a cycle, and reads as false (R10.4)."""
    kind = type(error).__name__
    _report_once(
        vm,
        "predicate",
        kind,
        lambda: (
            f"{type(vm).__name__}: a command predicate raised {kind} ({error}); it reads as false"
        ),
    )


# ── R19.7 Writes to a view-model that is not activated ───────────────────────


def note_inactive_write(state: VMState) -> None:
    """A write of *state*, whose view-model has computeds and is not activated, was accepted.

    The check waits for the later task: a construct in the same task activates
    the view-model in time. The caller read the switch.
    """
    if _is_reported(type(state.vm), "inactive"):
        return
    with _lock:
        _state.waiting.inactive[state.computeds[0].node.index] = state
    _schedule()


def _check_activation(state: VMState) -> None:
    vm = state.vm
    if vm._reactive_activated or _disposal_started(vm):
        return
    names = ", ".join(entry.name for entry in state.computeds)
    _report_once(
        vm,
        "inactive",
        "",
        lambda: (
            f"{type(vm).__name__}: registered state changed while the view-model was not "
            f"activated, so its computeds ({names}) were not announced; construct, bind, own or "
            "contain it, or call activate()"
        ),
    )


# ── R19.8 Equal keys ─────────────────────────────────────────────────────────


def note_equal_key(state: VMState, started: object, key: object, default_equality: bool) -> None:
    """Only the difference between *started* and *key* starts the next load of a keyed driver."""
    vm = state.vm
    kind = "equal-key" if default_equality else "equal-key-custom"
    if not _is_on(vm) or _is_reported(type(vm), kind):
        return
    if graph.probe(lambda: structurally_equal(started, key)).result is not True:
        return
    advice = (
        "key() returned a new object that == finds different; pass an equals that compares the "
        "fields, or use a tuple, a dataclass or a primitive key"
        if default_equality
        else "its equals reported a difference; pass an equality that compares the nested values, "
        "or a primitive key"
    )
    _report_once(
        vm,
        kind,
        "",
        lambda: (
            f"{type(vm).__name__}: a keyed resource reloaded with a key that is structurally equal "
            f"to the key of its last load, because {advice}"
        ),
    )


# ── R19.9 Late state ─────────────────────────────────────────────────────────


def note_late_state(state: VMState, names: list[str]) -> None:
    """State *names* was registered on an activated view-model (R3.13), whose switch is on."""
    vm = state.vm
    _report_once(
        vm,
        "late-state",
        "",
        lambda: (
            f"{type(vm).__name__}: state {', '.join(names)} registered after activation; readers "
            "in other view-models that read it before are not refreshed. Register state in the "
            "constructor"
        ),
    )
