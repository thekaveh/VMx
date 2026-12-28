"""Registered reactive state on a view-model (proposal R3, R5.6, §4.4).

The bodies of the underscore helpers of ``ComponentVMBase``: ``_observable``
registers public state, ``_computed`` wraps ``property`` getters as computed
nodes, ``_signal`` and ``_memo`` make private nodes, ``_invalidate`` writes the
invalidation nodes of named computeds, and ``_change`` opens a change scope.

The record of a view-model, :class:`VMState`, owns its nodes (``NodeOwner``):
its label is ``<Class>(<name>)``, it is disposing once its identity published
Disposed, and its development switch is its hub's (R19.11, the owner decision of
2026-12-13). It is the instance attribute ``_reactive_state``, made at the first
registration, because a forwarding decorator skips the base initializer
(ADR-0221). An instance attribute keys the record by identity, so a view-model
whose class defines ``__eq__`` registers too, and the record's references to its
view-model form a cycle that the collector frees with it.

A registered name gets one data descriptor on the instance's class, installed at
the first registration of that name on that class (§4.4). For an instance that
registered the name, its getter is a tracked read of the node, and an
assignment raises ``AttributeError`` (state) or goes to the property's setter
(computed). For any other instance it delegates to the attribute it replaced.
"""

from __future__ import annotations

import operator
import sys
import threading
import weakref
from collections.abc import Callable, Mapping
from contextlib import AbstractContextManager
from functools import partial
from types import ModuleType
from typing import TYPE_CHECKING, Any, Generic, Protocol, TypeVar, cast

from vmx._reactive import native
from vmx._reactive.activation import baseline_late
from vmx._reactive.command_tracking import CommandFrame
from vmx._reactive.development import development_diagnostics_for
from vmx._reactive.errors import ReactiveCycleError
from vmx._reactive.graph import (
    DerivedNode,
    Equality,
    ReactiveNode,
    _report_stream_fed,
    assert_writable,
    bump_versions,
    change,
    is_consumer_read,
    read_derived,
    read_source,
    write_sources,
)
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.message_hub import MessageHub

if TYPE_CHECKING:
    from vmx._reactive.reactions import Reaction
    from vmx.components.base import ComponentVMBase

T = TypeVar("T")

_MISSING: Any = object()


# ── The record of a view-model (R3, R19.11) ──────────────────────────────────


def label_of(vm: ComponentVMBase) -> str:
    """``<Class>(<name>)``: the class of the instance and its name (R9.6)."""
    try:
        name = vm.name
    except Exception:
        name = "?"
    return f"{type(vm).__name__}({name})"


def hub_diagnostics(identity: ComponentVMBase) -> bool:
    """The development switch of *identity*'s hub, else ``sys.flags.dev_mode`` (R19.11)."""
    hub = identity._hub
    if isinstance(hub, MessageHub):
        return hub._development_diagnostics
    return bool(sys.flags.dev_mode)


class _StateEntry:
    __slots__ = ("node",)

    def __init__(self, node: ReactiveNode) -> None:
        self.node = node


class _ComputedEntry:
    __slots__ = ("getter", "invalidation", "name", "node", "prop")

    def __init__(self, state: VMState, name: str, prop: property, equality: Equality) -> None:
        vm = state.vm
        self.name = name
        #: The most-derived property at registration, whose getter the node evaluates (R3.2).
        self.prop = prop
        self.getter = cast(Callable[[Any], Any], prop.fget)
        #: Bumped by ``_invalidate``; the node and every plain read of the getter read it (R3.10).
        self.invalidation = ReactiveNode("invalidation", state, f"{name}:invalidate", 0)
        invalidation = self.invalidation
        getter = self.getter

        def evaluate(_previous: Any) -> Any:
            read_source(invalidation)
            return getter(vm)

        self.node = DerivedNode("computed", state, name, evaluate, equality)
        self.node.publish = partial(vm._notify_property_changed, name)


class VMState:
    """The registered names and nodes of one view-model or decorator, and their owner (R3)."""

    __slots__ = (
        "__weakref__",
        "_label",
        "announcements",
        "command_frames",
        "computeds",
        "decorators",
        "entries",
        "identity",
        "natives",
        "pending_decorators",
        "private_count",
        "private_nodes",
        "reactions",
        "vm",
    )

    def __init__(self, vm: ComponentVMBase, identity: ComponentVMBase) -> None:
        self.vm = vm
        #: The canonical ownership identity, the view-model itself unless *vm* is a decorator.
        #: Disposal, the Disposed state and the development switch follow it (R3.8).
        self.identity = identity
        self.entries: dict[str, _StateEntry | _ComputedEntry] = {}
        #: The registered computeds in index order (R3.5, R4.1 step 3).
        self.computeds: list[_ComputedEntry] = []
        #: The decorators that registered on this identity, held weakly, in join order (R3.8).
        self.decorators: list[weakref.ref[ComponentVMBase]] = []
        #: Set when a decorator joined an activated identity: its next trigger activates it.
        self.pending_decorators = False
        self.private_count = 0
        self._label: str | None = None
        #: The native nodes of the view-model by property name, made at the first read of
        #: each inside a frame; None until then and after Disposed (R15.1, vmx._reactive.native).
        self.natives: dict[str, ReactiveNode] | None = None
        #: The announcement nodes that frames made of the names this identity, or a
        #: decorator of it, announces by hand; None until then and once ``property_changed``
        #: completed (R15.3, vmx._reactive.native).
        self.announcements: native.Announcements | None = None
        #: The predicate frames of the commands that the helpers made for this identity, held
        #: weakly, for its graph release (R10.9, R17.1).
        self.command_frames: list[weakref.ref[CommandFrame]] = []
        #: The nodes of the signals and memos, for the graph release (R17.1).
        self.private_nodes: weakref.WeakSet[ReactiveNode] = weakref.WeakSet()
        #: The reactions registered on this identity, in index order (R12).
        self.reactions: list[Reaction] = []

    @property
    def label(self) -> str:
        """``<Class>(<vm name>)`` (R9.6); the name is immutable, so it is read once."""
        if self._label is None:
            self._label = label_of(self.vm)
        return self._label

    @property
    def disposing(self) -> bool:
        """True once the identity published Disposed (R5.6, R6.2, R9.5)."""
        return self.identity._status is ConstructionStatus.DISPOSED

    @property
    def development_diagnostics(self) -> bool:
        """The switch of the identity's hub: a ``MessageHub``'s own, else ``sys.flags.dev_mode``.

        R19.11, option 1 of the owner decision of 2026-12-13 (follow the hub);
        ``set_development_diagnostics`` overrides it (R19.13).
        """
        return hub_diagnostics(self.identity)

    def add_decorator(self, decorator: ComponentVMBase) -> None:
        """R3.8: a decorator registered on this identity; the released entries are dropped."""
        refs = [ref for ref in self.decorators if ref() is not None]
        refs.append(weakref.ref(decorator))
        self.decorators = refs
        if self.vm._reactive_activated:
            # Never inside the decorator's own initializer (R4.5): the identity's next trigger.
            self.pending_decorators = True

    def take_decorators(self) -> list[ComponentVMBase]:
        """The live decorators in join order, for a cascade; the pending mark is cleared."""
        self.pending_decorators = False
        live: list[ComponentVMBase] = []
        refs: list[weakref.ref[ComponentVMBase]] = []
        for ref in self.decorators:
            decorator = ref()
            if decorator is not None:
                live.append(decorator)
                refs.append(ref)
        self.decorators = refs
        return live


class _ReleasedOwner:
    """The owner of a signal or memo made after disposal started: released at once (R3.4)."""

    __slots__ = ("label",)

    disposing = True
    development_diagnostics = False

    def __init__(self, label: str) -> None:
        self.label = label


def state_of(vm: ComponentVMBase) -> VMState:
    """The record of *vm*, made at the first call; a decorator joins its identity's list (R3.8)."""
    state = vm._reactive_state
    if state is not None:
        return state
    from vmx.components.base import ComponentVMBase

    identity = getattr(vm, "_ownership_identity", None)
    if not isinstance(identity, ComponentVMBase):
        raise RuntimeError(f"{label_of(vm)}: the wrapped view-model is not a VMx view-model")
    created = VMState(vm, identity)
    state = cast(VMState, vm.__dict__.setdefault("_reactive_state", created))
    if state is created and identity is not vm:
        state_of(identity).add_decorator(vm)
    return state


def _disposal_started(vm: ComponentVMBase) -> bool:
    """R13.3 step 1 of the identity: registrations are released from here (R3.4)."""
    identity = getattr(vm, "_ownership_identity", vm)
    return bool(getattr(identity, "_reactive_disposal_started", False))


# ── Class descriptors (§4.4, R3.3) ───────────────────────────────────────────


def _is_data_descriptor(attribute: object) -> bool:
    kind = type(attribute)
    return hasattr(kind, "__set__") or hasattr(kind, "__delete__")


def _class_attribute(cls: type, name: str) -> Any:
    """The attribute *name* on the MRO of *cls* as normal lookup finds it, or ``_MISSING``."""
    for klass in cls.__mro__:
        namespace = vars(klass)
        if name in namespace:
            return namespace[name]
    return _MISSING


def _unwrap(attribute: Any) -> Any:
    """The attribute that a VMx descriptor replaced (R3.3)."""
    while isinstance(attribute, _RegisteredAttribute):
        attribute = attribute.replaced
    return attribute


def _registered(instance: ComponentVMBase, name: str) -> _StateEntry | _ComputedEntry | None:
    state = instance._reactive_state
    return None if state is None else state.entries.get(name)


class _RegisteredAttribute:
    """The data descriptor of one registered name on a class (§4.4)."""

    __slots__ = ("name", "original", "replaced")

    def __init__(self, name: str, replaced: Any) -> None:
        self.name = name
        #: The attribute that lookup found before this descriptor, or ``_MISSING``.
        self.replaced = replaced
        #: ``replaced`` without the VMx descriptors: a registered computed reads through this
        #: descriptor only when it wraps the getter that the node evaluates, so a subclass
        #: getter's ``super().name`` calls the base getter.
        self.original = _unwrap(replaced)

    def __get__(self, instance: ComponentVMBase | None, owner: type | None = None) -> Any:
        if instance is not None:
            entry = _registered(instance, self.name)
            if isinstance(entry, _StateEntry):
                return read_source(entry.node)
            if entry is not None and entry.prop is self.original:
                return _read_computed(instance, entry)
            if not _is_data_descriptor(self.replaced):
                namespace = instance.__dict__
                if self.name in namespace:
                    return namespace[self.name]
        replaced = self.replaced
        if replaced is _MISSING:
            if instance is None:
                raise AttributeError(
                    f"type object {getattr(owner, '__name__', owner)!r} has no attribute "
                    f"{self.name!r}"
                )
            raise AttributeError(
                f"{type(instance).__name__!r} object has no attribute {self.name!r}"
            )
        get = getattr(type(replaced), "__get__", None)
        return replaced if get is None else get(replaced, instance, owner)

    def __set__(self, instance: ComponentVMBase, value: Any) -> None:
        entry = _registered(instance, self.name)
        if isinstance(entry, _StateEntry):
            raise AttributeError(
                f"{label_of(instance)}: '{self.name}' is registered state; write it with its writer"
            )
        if entry is not None and entry.prop is self.original:
            # R3.2: an assignment goes to the property's setter unchanged.
            entry.prop.__set__(instance, value)
            return
        replaced = self.replaced
        if _is_data_descriptor(replaced):
            type(replaced).__set__(replaced, instance, value)
        else:
            instance.__dict__[self.name] = value

    def __delete__(self, instance: ComponentVMBase) -> None:
        entry = _registered(instance, self.name)
        if entry is not None and (isinstance(entry, _StateEntry) or entry.prop is self.original):
            raise AttributeError(f"{label_of(instance)}: '{self.name}' is registered")
        replaced = self.replaced
        if _is_data_descriptor(replaced):
            type(replaced).__delete__(replaced, instance)
            return
        try:
            del instance.__dict__[self.name]
        except KeyError:
            raise AttributeError(self.name) from None


def _install(cls: type, name: str) -> None:
    """Install the descriptor of *name* on *cls* at its first registration there."""
    if not isinstance(vars(cls).get(name), _RegisteredAttribute):
        setattr(cls, name, _RegisteredAttribute(name, _class_attribute(cls, name)))


_library_names_cache: weakref.WeakKeyDictionary[type, frozenset[str]] = weakref.WeakKeyDictionary()


def _library_names(cls: type) -> frozenset[str]:
    """R3.3: the names in ``vars()`` of each class of the MRO from a ``vmx.`` module, per class.

    A descriptor that a registration on a library class instance installed is
    no library name, so the result does not depend on the order of registrations.
    """
    names = _library_names_cache.get(cls)
    if names is None:
        names = frozenset(
            name
            for klass in cls.__mro__
            if getattr(klass, "__module__", "").startswith("vmx.")
            for name, value in vars(klass).items()
            if not isinstance(value, _RegisteredAttribute)
        )
        _library_names_cache[cls] = names
    return names


def _usage_error(vm: ComponentVMBase, name: str, reason: str) -> RuntimeError:
    return RuntimeError(f"{label_of(vm)}: '{name}' {reason}")


def _check_name(vm: ComponentVMBase, name: str, seen: set[str]) -> Any:
    """The R3.3 checks every registered name takes; return its unwrapped class attribute.

    They run before the record is made, so a refused first registration leaves none.
    """
    state = vm._reactive_state
    if name in seen or (state is not None and name in state.entries):
        raise _usage_error(vm, name, "is already registered")
    cls = type(vm)
    if name in _library_names(cls):
        raise _usage_error(vm, name, "is a member of a VMx library class (a native node)")
    if name in vars(vm):
        raise _usage_error(vm, name, "is already an attribute of the instance")
    seen.add(name)
    return _unwrap(_class_attribute(cls, name))


# ── Reads of a registered computed (R3.9, R3.10, R5.6) ───────────────────────


def _diagnostics() -> ModuleType:
    """The development diagnostics, which import this module (R19)."""
    from vmx._reactive import diagnostics

    return diagnostics


def _note_write(owner: object) -> None:
    """An accepted write of *owner*: a computed of a view-model that is not activated missed it.

    R4.5: nothing announces it, which development reports (R19.7).
    """
    if (
        isinstance(owner, VMState)
        and owner.computeds
        and not owner.vm._reactive_activated
        and development_diagnostics_for(owner)
    ):
        _diagnostics().note_inactive_write(owner)


class _PlainReads(threading.local):
    """The registered getters whose plain call runs on this thread (R3.10, R16.8)."""

    def __init__(self) -> None:
        self.running: set[int] = set()


_plain = _PlainReads()


def _read_computed(instance: ComponentVMBase, entry: _ComputedEntry) -> Any:
    if instance._reactive_activated:
        # R3.9; R5.6: after Disposed, the last outcome, recording nothing.
        value = read_derived(entry.node)
        if is_consumer_read():
            state = cast(VMState, instance._reactive_state)
            if development_diagnostics_for(state):
                _diagnostics().note_read(state, entry.node)
        return value
    # R3.10: a plain getter in the caller's frame; the invalidation node lets
    # ``_invalidate`` reach every frame that read it. After Disposed the node
    # records nothing and the getter is called the same way (R5.6).
    read_source(entry.invalidation)
    running = _plain.running
    key = id(entry)
    if key in running:
        label = cast(VMState, instance._reactive_state).label
        raise ReactiveCycleError(f"{label}.{entry.name} was read during its own evaluation")
    running.add(key)
    try:
        return entry.getter(instance)
    finally:
        running.discard(key)


# ── Writers, signals and memos (R3.1, R3.11) ─────────────────────────────────


class StateWriter(Protocol):
    """``writer(**patch)``: one write of every key of *patch* (R3.1, R6.1)."""

    def __call__(self, **patch: Any) -> None: ...


class _Writer:
    __slots__ = ("_nodes", "_state")

    def __init__(self, state: VMState, nodes: dict[str, ReactiveNode]) -> None:
        self._state = state
        self._nodes = nodes

    def __call__(self, **patch: Any) -> None:
        changes: list[tuple[ReactiveNode, Any]] = []
        for key, value in patch.items():
            node = self._nodes.get(key)
            if node is None:
                # Before anything is written (R3.1).
                raise RuntimeError(f"{self._state.label}: the writer has no state key '{key}'")
            changes.append((node, value))
        if write_sources(changes):
            _note_write(self._state)


def _ignore(**_patch: Any) -> None:
    """The writer of a registration after disposal started: it ignores every call (R3.4)."""


class Signal(Generic[T]):
    """A private source value of a view-model (R3.11), never announced."""

    __slots__ = ("_node",)

    def __init__(self, node: ReactiveNode) -> None:
        self._node = node

    @property
    def value(self) -> T:
        """A tracked read (R5.1)."""
        return cast(T, read_source(self._node))

    @value.setter
    def value(self, value: T) -> None:
        """One write (R6.1); ignored once the view-model published Disposed (R6.2)."""
        if write_sources(((self._node, value),)):
            _note_write(self._node.owner)

    def peek(self) -> T:
        """The value, recording nothing (R5.5)."""
        return cast(T, self._node.value)


class Memo(Generic[T]):
    """A private derived value of a view-model (R3.11): lazy, memoized, never announced."""

    __slots__ = ("_invalidation", "_node")

    def __init__(self, node: DerivedNode, invalidation: ReactiveNode) -> None:
        self._node = node
        self._invalidation = invalidation

    @property
    def value(self) -> T:
        """A tracked read that brings the memo up to date (R3.11, R5.4)."""
        return cast(T, read_derived(self._node))

    def peek(self) -> T:
        """Bring the memo up to date, recording nothing (R5.5)."""
        return cast(T, read_derived(self._node, False))

    def invalidate(self) -> None:
        """One write that makes the memo dirty (R3.11, R6.1)."""
        bump_versions((self._invalidation,))


def _private_owner(vm: ComponentVMBase) -> tuple[VMState | _ReleasedOwner, int]:
    """The owner of a new signal or memo and its number; released after disposal started (R3.4)."""
    if _disposal_started(vm):
        return _ReleasedOwner(label_of(vm)), 0
    state = state_of(vm)
    state.private_count += 1
    return state, state.private_count


def _keep_private(owner: VMState | _ReleasedOwner, *nodes: ReactiveNode) -> None:
    if isinstance(owner, VMState):
        owner.private_nodes.update(nodes)


# ── The helpers (§4.4) ───────────────────────────────────────────────────────


def observable(
    vm: ComponentVMBase, equals: Mapping[str, Equality] | None, initial: Mapping[str, Any]
) -> StateWriter:
    """R3.1: one state node per key of *initial*, in key order; return the writer.

    Registration announces nothing. On an activated view-model it is one write
    that evaluates its registered computeds again (R3.13); the state is
    registered whatever that write's drain does, and a failure of the drain goes
    to the stream-fed route.
    """
    assert_writable("_observable()")
    if _disposal_started(vm):
        return _ignore
    seen: set[str] = set()
    for name in initial:
        if _is_data_descriptor(_check_name(vm, name, seen)):
            raise _usage_error(vm, name, "names an accessor on the class")
    comparers = dict(equals or {})
    for name in comparers:
        if name not in initial:
            raise _usage_error(vm, name, "has an equality but is not a state key")
    state = state_of(vm)
    cls = type(vm)
    nodes: dict[str, ReactiveNode] = {}
    for name, value in initial.items():
        node = ReactiveNode("state", state, name, value, comparers.get(name) or operator.eq)
        node.publish = partial(vm._notify_property_changed, name)
        nodes[name] = node
    for name, node in nodes.items():
        state.entries[name] = _StateEntry(node)
        _install(cls, name)
    if nodes and vm._reactive_activated and development_diagnostics_for(state):
        _diagnostics().note_late_state(state, list(nodes))
    if nodes and vm._reactive_activated and state.computeds:
        try:
            bump_versions([entry.invalidation for entry in state.computeds])
        except Exception as error:
            _report_stream_fed(error, "The late state registration of %s failed", state.label)
    if state.identity is not vm:
        native.registered(vm, nodes)
    return _Writer(state, nodes)


def computed(vm: ComponentVMBase, names: tuple[str, ...], equals: Mapping[str, Equality]) -> None:
    """R3.2: one computed node per name, positional names first, then keyword names (R3.5).

    Each name must be a ``property`` with a getter on the class. Before
    activation a read calls the getter directly (R3.10); on an activated
    view-model the new computeds take their silent baselines at once (R4.3).
    """
    assert_writable("_computed()")
    if _disposal_started(vm):
        return
    specs: list[tuple[str, Equality]] = [(name, operator.eq) for name in names]
    specs.extend(equals.items())
    seen: set[str] = set()
    props: list[property] = []
    for name, _equality in specs:
        attribute = _check_name(vm, name, seen)
        if not isinstance(attribute, property) or attribute.fget is None:
            raise _usage_error(vm, name, "is not a property with a getter on the class")
        props.append(attribute)
    state = state_of(vm)
    cls = type(vm)
    entries = [
        _ComputedEntry(state, name, prop, equality)
        for (name, equality), prop in zip(specs, props, strict=True)
    ]
    for entry in entries:
        state.entries[entry.name] = entry
        state.computeds.append(entry)
        _install(cls, entry.name)
    if vm._reactive_activated:
        baseline_late([entry.node for entry in entries])
    if state.identity is not vm:
        native.registered(vm, [entry.name for entry in entries])


def signal(vm: ComponentVMBase, initial: T, equals: Equality | None) -> Signal[T]:
    """R3.11: a private signal; released at once after disposal started (R3.4)."""
    assert_writable("_signal()")
    owner, number = _private_owner(vm)
    node = ReactiveNode("signal", owner, f"signal#{number}", initial, equals or operator.eq)
    _keep_private(owner, node)
    return Signal(node)


def memo(vm: ComponentVMBase, fn: Callable[[T | None], T], equals: Equality | None) -> Memo[T]:
    """R3.11: a private memo whose function receives the previous value (None at first)."""
    assert_writable("_memo()")
    owner, number = _private_owner(vm)
    label = f"memo#{number}"
    invalidation = ReactiveNode("invalidation", owner, f"{label}:invalidate", 0)

    def evaluate(previous: Any) -> Any:
        read_source(invalidation)
        return fn(previous)

    node = DerivedNode("memo", owner, label, evaluate, equals or operator.eq)
    _keep_private(owner, node, invalidation)
    return Memo(node, invalidation)


def invalidate(vm: ComponentVMBase, names: tuple[str, ...]) -> None:
    """R6.1: one write of the invalidation nodes of the named registered computeds.

    A name that is not a registered computed raises before anything is written (R3.3).
    """
    assert_writable("_invalidate()")
    state = vm._reactive_state
    nodes: list[ReactiveNode] = []
    for name in names:
        entry = None if state is None else state.entries.get(name)
        if not isinstance(entry, _ComputedEntry):
            raise RuntimeError(f"{label_of(vm)}: '{name}' is not a registered computed")
        nodes.append(entry.invalidation)
    bump_versions(nodes)
    _note_write(state)


def change_scope() -> AbstractContextManager[None]:
    """R7: ``with vm._change(): ...``, one change; the block must not contain ``await``."""
    return change()
