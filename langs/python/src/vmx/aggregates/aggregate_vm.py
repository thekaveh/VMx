"""AggregateVM1 through AggregateVM6 — fixed-arity tuples of heterogeneous component VMs.

Each AggregateVMN holds N component slots populated lazily by factories at construct time.
See spec/08-aggregate-vm.md and ADR-0007 (arity 6 added per ADR-0034).
"""

from __future__ import annotations

from collections.abc import Callable
from contextlib import ExitStack
from functools import wraps
from threading import RLock
from typing import Generic, TypeVar, overload

from typing_extensions import deprecated

from vmx._reactive import native as _native
from vmx._reactive.activation import activate_attached
from vmx._reactive.graph import in_frame
from vmx._renamed_keywords import UNSET, _Unset, resolve_required
from vmx.components._ownership import (
    _exclusive_ownership_reservation_batch,
    _ParentCompositeVM,
    _ParentTransfer,
)
from vmx.components._unowned_candidates import dispose_unowned_candidates
from vmx.components.base import (
    _ComponentVMBase,
    _dispose_children_then_self,
    _notify_committed,
    _selection_input_scope,
)
from vmx.components.protocols import ComponentVMProto, ViewModelType
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

V1 = TypeVar("V1", bound=ComponentVMProto)
V2 = TypeVar("V2", bound=ComponentVMProto)
V3 = TypeVar("V3", bound=ComponentVMProto)
V4 = TypeVar("V4", bound=ComponentVMProto)
V5 = TypeVar("V5", bound=ComponentVMProto)
V6 = TypeVar("V6", bound=ComponentVMProto)
A = TypeVar("A", bound="_AggregateVMBase")
C = TypeVar("C", bound=ComponentVMProto)


def _slot_property(slot_name: str) -> str:
    """The public property of a slot field: ``_component1`` is ``component_1``."""
    return f"component_{slot_name.removeprefix('_component')}"


class _AggregateParent(_ParentCompositeVM):
    """Fixed-slot parent: selectable nowhere and never transferable out."""

    def __init__(self, aggregate: _AggregateVMBase) -> None:
        self._aggregate = aggregate

    @property
    def owner(self) -> _ComponentVMBase:
        return self._aggregate

    @property
    def owner_parent(self) -> _ParentCompositeVM | None:
        return self._aggregate._parent

    @property
    def current_child(self) -> None:
        return None

    @property
    def supports_child_selection(self) -> bool:
        return False

    def select_child(self, vm: _ComponentVMBase) -> None:
        del vm

    def deselect_child(self, vm: _ComponentVMBase) -> None:
        del vm

    def contains_child(self, vm: _ComponentVMBase) -> bool:
        identity = vm._ownership_identity
        return any(
            isinstance(child, _ComponentVMBase) and child._ownership_identity is identity
            for child in self._aggregate.components()
        )

    def detach_for_transfer(self, vm: _ComponentVMBase) -> _ParentTransfer:
        del vm
        raise ValueError("a fixed aggregate slot cannot be transferred")


class _AggregateVMBase(_ComponentVMBase):
    """Shared exclusive-parent wiring for fixed aggregate slots."""

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
    ) -> None:
        super().__init__(name=name, hint=hint, hub=hub, dispatcher=dispatcher)
        self._aggregate_lock = RLock()
        self._aggregate_parent = _AggregateParent(self)
        # Set once, under ``_lifecycle_lock``, by the first ``dispose()``.
        self._dispose_requested = False

    def components(self) -> list[ComponentVMProto]:
        raise NotImplementedError

    def _reactive_children(self) -> list[_ComponentVMBase]:
        """The activation cascade visits the slots in order (R4.1 step 2).

        It reads the slot fields and calls neither ``components()`` nor
        ``__getattr__``, which a subclass may define: a hub helper activates its
        sender (R4.2 f), and it needs no member of it.
        """
        fields = vars(self)
        children: list[_ComponentVMBase] = []
        slot = 1
        while (name := f"_component{slot}") in fields:
            child = fields[name]
            if isinstance(child, _ComponentVMBase):
                children.append(child)
            slot += 1
        return children

    def _build_candidate(self, built: list[ComponentVMProto], factory: Callable[[], C]) -> C:
        """Run one slot factory.

        When it raises, the candidates that earlier factories of the same
        population built are disposed, then the failure propagates (#1324).
        """
        try:
            candidate = factory()
        except BaseException:
            dispose_unowned_candidates(self._aggregate_parent, built)
            raise
        built.append(candidate)
        return candidate

    def _validate_new_slots(self, slots: tuple[ComponentVMProto, ...]) -> None:
        identities: set[int] = set()
        for child in slots:
            if child is None:
                # An empty slot is invalid (spec/08 §2); reject it before any
                # slot is committed, as the other flavors' preflight does.
                raise ValueError("aggregate factory returned None")
            identity = child._ownership_identity if isinstance(child, _ComponentVMBase) else child
            if id(identity) in identities:
                raise ValueError(
                    "aggregate factories returned the same canonical component identity twice"
                )
            identities.add(id(identity))
            if isinstance(child, _ComponentVMBase):
                ownership_parent = child._ownership_parent
                if ownership_parent is not None:
                    raise ValueError(f"component {child.name!r} already has a parent")
                if child._ownership_identity._member_owner is not None:
                    raise ValueError(f"component {child.name!r} already has an owner")
            cursor: _ParentCompositeVM | None = self._aggregate_parent
            while cursor is not None:
                if cursor.owner._ownership_identity is identity:
                    raise ValueError("aggregate ownership would create a parent cycle")
                cursor = cursor.owner_parent

    def _replace_slot_parents(
        self,
        old_slots: tuple[ComponentVMProto | None, ...],
        new_slots: tuple[ComponentVMProto, ...],
    ) -> None:
        for child in old_slots:
            if isinstance(child, _ComponentVMBase) and child._parent is self._aggregate_parent:
                child._set_parent(None)
        for child in new_slots:
            if isinstance(child, _ComponentVMBase):
                child._set_parent(self._aggregate_parent)

    def _replace_slots(
        self,
        slot_names: tuple[str, ...],
        new_slots: tuple[ComponentVMProto, ...],
    ) -> bool:
        """Replace the slots, then publish each in order. False when nothing was replaced.

        While native tracking is on, the replacement is one library mutation:
        the slot nodes commit where the slots are stored, and settle once, after
        the slot notifications (R15.2). A failure of that drain is stream-fed.
        The caller's slot lock stays held.
        """
        if _native.active:
            # Inside a construct hook: a failure of its drain is stream-fed, as a status
            # transition's is.
            return _native.run(
                None,
                lambda: self._replace_and_publish_slots(slot_names, new_slots),
                stream_fed=True,
            )
        return self._replace_and_publish_slots(slot_names, new_slots)

    def _replace_and_publish_slots(
        self,
        slot_names: tuple[str, ...],
        new_slots: tuple[ComponentVMProto, ...],
    ) -> bool:
        if not self._replace_slots_now(slot_names, new_slots):
            return False
        for name in slot_names:
            _notify_committed(self, _slot_property(name))
        return True

    def _replace_slots_now(
        self,
        slot_names: tuple[str, ...],
        new_slots: tuple[ComponentVMProto, ...],
    ) -> bool:
        """Replace the slots. The slot lock is released before the scope closes (ADR-0242).

        The slots of an activated aggregate are activated once committed, before
        their construct and also when disposing an old slot raised (R4.2 c). The
        caller's slot lock stays held: it already wraps the slot factories and
        constructs.
        """
        try:
            with _selection_input_scope():
                return self._replace_slots_under_scope(slot_names, new_slots)
        finally:
            activate_attached(
                self,
                [
                    child
                    for name, child in zip(slot_names, new_slots, strict=True)
                    if isinstance(child, _ComponentVMBase) and getattr(self, name) is child
                ],
            )

    def _replace_slots_under_scope(
        self,
        slot_names: tuple[str, ...],
        new_slots: tuple[ComponentVMProto, ...],
    ) -> bool:
        reservable = tuple(child for child in new_slots if isinstance(child, _ComponentVMBase))
        with self._aggregate_lock, ExitStack() as reservation:
            try:
                reservation.enter_context(_exclusive_ownership_reservation_batch(reservable))
                old_slots = tuple(getattr(self, name) for name in slot_names)
                self._validate_new_slots(new_slots)
            except BaseException:
                # The preflight refused the population: the old slots stay,
                # and the candidates nobody else owns are disposed (#1324).
                reservation.close()
                dispose_unowned_candidates(self._aggregate_parent, new_slots)
                raise
            if self._status is ConstructionStatus.DISPOSED:
                # The dispose cascade owns the current slots (LIFE-015).
                _dispose_children_then_self(new_slots, lambda: None)
                return False
            first_error: BaseException | None = None
            for child in old_slots:
                if child is None:
                    continue
                try:
                    child.dispose()
                except BaseException as error:
                    if first_error is None:
                        first_error = error
            disposed = self.status is ConstructionStatus.DISPOSED
            if not disposed:
                # A foreign dispose publishes DISPOSED under ``_lifecycle_lock``.
                # The final check and the commit run under it as one step, so no
                # slot is committed to a disposed aggregate (spec/08 §4).
                with self._lifecycle_lock:
                    disposed = self._is_disposed()
                    if not disposed:
                        for name, child in zip(slot_names, new_slots, strict=True):
                            setattr(self, name, child)
                        # R15.2: the slot nodes commit where the slots are stored.
                        if _native.active:
                            _native.commit(self, *map(_slot_property, slot_names))
            if disposed:
                try:
                    _dispose_children_then_self(new_slots, lambda: None)
                except BaseException as error:
                    if first_error is None:
                        first_error = error
                if first_error is not None:
                    raise first_error
                return False
            self._replace_slot_parents(old_slots, new_slots)
            if first_error is not None:
                for name in slot_names:
                    _notify_committed(self, _slot_property(name))
                raise first_error
            return True

    def _dispose_aggregate_slots(self, slot_names: tuple[str, ...]) -> None:
        # The first step of every arity's dispose(). R5.7: refused inside an
        # evaluation frame before anything changes, else untracked.
        if _native.active and in_frame():
            _native.call("dispose()", lambda: self._dispose_aggregate_slots(slot_names))
            return
        # A re-entrant or concurrent dispose returns at once (spec/02 §7.1).
        with self._lifecycle_lock:
            if self._dispose_requested:
                return
            self._dispose_requested = True

        def slots() -> tuple[ComponentVMProto | None, ...]:
            # Read when the cascade starts, under the aggregate lock, so the
            # snapshot waits for an active slot replacement (spec/08 §4).
            with self._aggregate_lock:
                return tuple(getattr(self, name) for name in slot_names)

        # LIFE-013 at the base's admitted-hook boundary (LIFE-015): a foreign
        # dispose disposes no slot while this aggregate's hook runs. No lock is
        # held here, so the hook can finish while this call waits.
        self._dispose_with_children_from(slots)


def _aggregate_transaction(method: Callable[[A], None]) -> Callable[[A], None]:
    """Serialize fixed-slot replacement through child construction and disposal."""

    @wraps(method)
    def guarded(self: A) -> None:
        with self._aggregate_lock:
            method(self)

    return guarded


# ---------------------------------------------------------------------------
# AggregateVM1
# ---------------------------------------------------------------------------


class AggregateVM1(Generic[V1], _AggregateVMBase):
    """Arity-1 aggregate viewmodel. A fixed tuple of one heterogeneous component VM.

    The component slot is populated lazily on construct() by invoking the factory
    provided via the builder.

    See spec/08-aggregate-vm.md and ADR-0007.
    """

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1],
    ) -> None: ...

    @overload
    @deprecated("factory1 is deprecated; use component_1 (#1593).")
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        factory1: Callable[[], V1],
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1] | _Unset = UNSET,
        factory1: Callable[[], V1] | _Unset = UNSET,
    ) -> None:
        slot1 = resolve_required("AggregateVM1", "component_1", component_1, "factory1", factory1)
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
        )
        self._factory1: Callable[[], V1] = slot1
        self._component1: V1 | None = None

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.AGGREGATE

    @property
    def component_1(self) -> V1 | None:
        """The first (and only) component slot; None until construct() is called."""
        if _native.active:
            _native.track(self, "component_1")
        return self._component1

    def components(self) -> list[ComponentVMProto]:
        """Component slots in declaration order; ``None`` slots omitted.

        Tree traversal (``walk``/``walk_expanded``/``find``) uses this typed
        accessor instead of probing ``component_{i}`` name strings bounded at a
        fixed arity, so traversal stays correct for any arity — including a
        future AggregateVM7+.
        """
        slots: tuple[ComponentVMProto | None, ...] = (self._component1,)
        return [c for c in slots if c is not None]

    @_aggregate_transaction
    def _on_construct(self) -> None:
        next1 = self._factory1()
        # On Reconstruct, the previous slot instance is in Destructed state but
        # still holds hub subscriptions and command Subjects. Dispose it before
        # overwriting so subscribers don't leak across the Reconstruct boundary.
        if not self._replace_slots(("_component1",), (next1,)):
            return
        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=True)
        )

    def _on_destruct(self) -> None:
        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=False)
        )

    def dispose(self) -> None:
        """Depth-first dispose (LIFE-013): the component slot first, then self.

        Subscribers observe the slot's Disposed before the aggregate's own
        Disposed. While a construct or destruct hook of the aggregate runs on
        another thread, the aggregate publishes Disposed first. It disposes the
        slot after that hook returns (LIFE-015). Every arity uses this order."""
        self._dispose_aggregate_slots(("_component1",))


# ---------------------------------------------------------------------------
# AggregateVM2
# ---------------------------------------------------------------------------


class AggregateVM2(Generic[V1, V2], _AggregateVMBase):
    """Arity-2 aggregate viewmodel. A fixed tuple of two heterogeneous component VMs."""

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1],
        component_2: Callable[[], V2],
    ) -> None: ...

    @overload
    @deprecated("factory1 to factory2 are deprecated; use component_1 to component_2 (#1593).")
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        factory1: Callable[[], V1],
        factory2: Callable[[], V2],
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1] | _Unset = UNSET,
        component_2: Callable[[], V2] | _Unset = UNSET,
        factory1: Callable[[], V1] | _Unset = UNSET,
        factory2: Callable[[], V2] | _Unset = UNSET,
    ) -> None:
        slot1 = resolve_required("AggregateVM2", "component_1", component_1, "factory1", factory1)
        slot2 = resolve_required("AggregateVM2", "component_2", component_2, "factory2", factory2)
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
        )
        self._factory1: Callable[[], V1] = slot1
        self._factory2: Callable[[], V2] = slot2
        self._component1: V1 | None = None
        self._component2: V2 | None = None

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.AGGREGATE

    @property
    def component_1(self) -> V1 | None:
        if _native.active:
            _native.track(self, "component_1")
        return self._component1

    @property
    def component_2(self) -> V2 | None:
        if _native.active:
            _native.track(self, "component_2")
        return self._component2

    def components(self) -> list[ComponentVMProto]:
        """Component slots in declaration order; ``None`` slots omitted.

        See ``AggregateVM1.components`` for the arity-independence rationale.
        """
        slots: tuple[ComponentVMProto | None, ...] = (
            self._component1,
            self._component2,
        )
        return [c for c in slots if c is not None]

    @_aggregate_transaction
    def _on_construct(self) -> None:
        # A failed factory disposes the candidates built before it (#1324).
        built: list[ComponentVMProto] = []
        next1 = self._build_candidate(built, self._factory1)
        next2 = self._build_candidate(built, self._factory2)
        # On Reconstruct, dispose previous slot instances before overwriting
        # so their hub subscriptions and command Subjects don't leak.
        if not self._replace_slots(("_component1", "_component2"), (next1, next2)):
            return

        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=True)
        )

    def _on_destruct(self) -> None:
        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=False)
        )

    def dispose(self) -> None:
        """Depth-first dispose (LIFE-013): each component slot first, then self.
        See AggregateVM1.dispose for the order while a hook runs on another
        thread."""
        self._dispose_aggregate_slots(("_component1", "_component2"))


# ---------------------------------------------------------------------------
# AggregateVM3
# ---------------------------------------------------------------------------


class AggregateVM3(Generic[V1, V2, V3], _AggregateVMBase):
    """Arity-3 aggregate viewmodel. A fixed tuple of three heterogeneous component VMs."""

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1],
        component_2: Callable[[], V2],
        component_3: Callable[[], V3],
    ) -> None: ...

    @overload
    @deprecated("factory1 to factory3 are deprecated; use component_1 to component_3 (#1593).")
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        factory1: Callable[[], V1],
        factory2: Callable[[], V2],
        factory3: Callable[[], V3],
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1] | _Unset = UNSET,
        component_2: Callable[[], V2] | _Unset = UNSET,
        component_3: Callable[[], V3] | _Unset = UNSET,
        factory1: Callable[[], V1] | _Unset = UNSET,
        factory2: Callable[[], V2] | _Unset = UNSET,
        factory3: Callable[[], V3] | _Unset = UNSET,
    ) -> None:
        slot1 = resolve_required("AggregateVM3", "component_1", component_1, "factory1", factory1)
        slot2 = resolve_required("AggregateVM3", "component_2", component_2, "factory2", factory2)
        slot3 = resolve_required("AggregateVM3", "component_3", component_3, "factory3", factory3)
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
        )
        self._factory1: Callable[[], V1] = slot1
        self._factory2: Callable[[], V2] = slot2
        self._factory3: Callable[[], V3] = slot3
        self._component1: V1 | None = None
        self._component2: V2 | None = None
        self._component3: V3 | None = None

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.AGGREGATE

    @property
    def component_1(self) -> V1 | None:
        if _native.active:
            _native.track(self, "component_1")
        return self._component1

    @property
    def component_2(self) -> V2 | None:
        if _native.active:
            _native.track(self, "component_2")
        return self._component2

    @property
    def component_3(self) -> V3 | None:
        if _native.active:
            _native.track(self, "component_3")
        return self._component3

    def components(self) -> list[ComponentVMProto]:
        """Component slots in declaration order; ``None`` slots omitted.

        See ``AggregateVM1.components`` for the arity-independence rationale.
        """
        slots: tuple[ComponentVMProto | None, ...] = (
            self._component1,
            self._component2,
            self._component3,
        )
        return [c for c in slots if c is not None]

    @_aggregate_transaction
    def _on_construct(self) -> None:
        # A failed factory disposes the candidates built before it (#1324).
        built: list[ComponentVMProto] = []
        next1 = self._build_candidate(built, self._factory1)
        next2 = self._build_candidate(built, self._factory2)
        next3 = self._build_candidate(built, self._factory3)
        # On Reconstruct, dispose previous slot instances before overwriting
        # so their hub subscriptions and command Subjects don't leak.
        if not self._replace_slots(
            ("_component1", "_component2", "_component3"), (next1, next2, next3)
        ):
            return

        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=True)
        )

    def _on_destruct(self) -> None:
        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=False)
        )

    def dispose(self) -> None:
        """Depth-first dispose (LIFE-013): each component slot first, then self.
        See AggregateVM1.dispose for the order while a hook runs on another
        thread."""
        self._dispose_aggregate_slots(("_component1", "_component2", "_component3"))


# ---------------------------------------------------------------------------
# AggregateVM4
# ---------------------------------------------------------------------------


class AggregateVM4(Generic[V1, V2, V3, V4], _AggregateVMBase):
    """Arity-4 aggregate viewmodel. A fixed tuple of four heterogeneous component VMs."""

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1],
        component_2: Callable[[], V2],
        component_3: Callable[[], V3],
        component_4: Callable[[], V4],
    ) -> None: ...

    @overload
    @deprecated("factory1 to factory4 are deprecated; use component_1 to component_4 (#1593).")
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        factory1: Callable[[], V1],
        factory2: Callable[[], V2],
        factory3: Callable[[], V3],
        factory4: Callable[[], V4],
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1] | _Unset = UNSET,
        component_2: Callable[[], V2] | _Unset = UNSET,
        component_3: Callable[[], V3] | _Unset = UNSET,
        component_4: Callable[[], V4] | _Unset = UNSET,
        factory1: Callable[[], V1] | _Unset = UNSET,
        factory2: Callable[[], V2] | _Unset = UNSET,
        factory3: Callable[[], V3] | _Unset = UNSET,
        factory4: Callable[[], V4] | _Unset = UNSET,
    ) -> None:
        slot1 = resolve_required("AggregateVM4", "component_1", component_1, "factory1", factory1)
        slot2 = resolve_required("AggregateVM4", "component_2", component_2, "factory2", factory2)
        slot3 = resolve_required("AggregateVM4", "component_3", component_3, "factory3", factory3)
        slot4 = resolve_required("AggregateVM4", "component_4", component_4, "factory4", factory4)
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
        )
        self._factory1: Callable[[], V1] = slot1
        self._factory2: Callable[[], V2] = slot2
        self._factory3: Callable[[], V3] = slot3
        self._factory4: Callable[[], V4] = slot4
        self._component1: V1 | None = None
        self._component2: V2 | None = None
        self._component3: V3 | None = None
        self._component4: V4 | None = None

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.AGGREGATE

    @property
    def component_1(self) -> V1 | None:
        if _native.active:
            _native.track(self, "component_1")
        return self._component1

    @property
    def component_2(self) -> V2 | None:
        if _native.active:
            _native.track(self, "component_2")
        return self._component2

    @property
    def component_3(self) -> V3 | None:
        if _native.active:
            _native.track(self, "component_3")
        return self._component3

    @property
    def component_4(self) -> V4 | None:
        if _native.active:
            _native.track(self, "component_4")
        return self._component4

    def components(self) -> list[ComponentVMProto]:
        """Component slots in declaration order; ``None`` slots omitted.

        See ``AggregateVM1.components`` for the arity-independence rationale.
        """
        slots: tuple[ComponentVMProto | None, ...] = (
            self._component1,
            self._component2,
            self._component3,
            self._component4,
        )
        return [c for c in slots if c is not None]

    @_aggregate_transaction
    def _on_construct(self) -> None:
        # A failed factory disposes the candidates built before it (#1324).
        built: list[ComponentVMProto] = []
        next1 = self._build_candidate(built, self._factory1)
        next2 = self._build_candidate(built, self._factory2)
        next3 = self._build_candidate(built, self._factory3)
        next4 = self._build_candidate(built, self._factory4)
        # On Reconstruct, dispose previous slot instances before overwriting
        # so their hub subscriptions and command Subjects don't leak.
        if not self._replace_slots(
            ("_component1", "_component2", "_component3", "_component4"),
            (next1, next2, next3, next4),
        ):
            return

        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=True)
        )

    def _on_destruct(self) -> None:
        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=False)
        )

    def dispose(self) -> None:
        """Depth-first dispose (LIFE-013): each component slot first, then self.
        See AggregateVM1.dispose for the order while a hook runs on another
        thread."""
        self._dispose_aggregate_slots(("_component1", "_component2", "_component3", "_component4"))


# ---------------------------------------------------------------------------
# AggregateVM5
# ---------------------------------------------------------------------------


class AggregateVM5(Generic[V1, V2, V3, V4, V5], _AggregateVMBase):
    """Arity-5 aggregate viewmodel. A fixed tuple of five heterogeneous component VMs."""

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1],
        component_2: Callable[[], V2],
        component_3: Callable[[], V3],
        component_4: Callable[[], V4],
        component_5: Callable[[], V5],
    ) -> None: ...

    @overload
    @deprecated("factory1 to factory5 are deprecated; use component_1 to component_5 (#1593).")
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        factory1: Callable[[], V1],
        factory2: Callable[[], V2],
        factory3: Callable[[], V3],
        factory4: Callable[[], V4],
        factory5: Callable[[], V5],
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1] | _Unset = UNSET,
        component_2: Callable[[], V2] | _Unset = UNSET,
        component_3: Callable[[], V3] | _Unset = UNSET,
        component_4: Callable[[], V4] | _Unset = UNSET,
        component_5: Callable[[], V5] | _Unset = UNSET,
        factory1: Callable[[], V1] | _Unset = UNSET,
        factory2: Callable[[], V2] | _Unset = UNSET,
        factory3: Callable[[], V3] | _Unset = UNSET,
        factory4: Callable[[], V4] | _Unset = UNSET,
        factory5: Callable[[], V5] | _Unset = UNSET,
    ) -> None:
        slot1 = resolve_required("AggregateVM5", "component_1", component_1, "factory1", factory1)
        slot2 = resolve_required("AggregateVM5", "component_2", component_2, "factory2", factory2)
        slot3 = resolve_required("AggregateVM5", "component_3", component_3, "factory3", factory3)
        slot4 = resolve_required("AggregateVM5", "component_4", component_4, "factory4", factory4)
        slot5 = resolve_required("AggregateVM5", "component_5", component_5, "factory5", factory5)
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
        )
        self._factory1: Callable[[], V1] = slot1
        self._factory2: Callable[[], V2] = slot2
        self._factory3: Callable[[], V3] = slot3
        self._factory4: Callable[[], V4] = slot4
        self._factory5: Callable[[], V5] = slot5
        self._component1: V1 | None = None
        self._component2: V2 | None = None
        self._component3: V3 | None = None
        self._component4: V4 | None = None
        self._component5: V5 | None = None

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.AGGREGATE

    @property
    def component_1(self) -> V1 | None:
        if _native.active:
            _native.track(self, "component_1")
        return self._component1

    @property
    def component_2(self) -> V2 | None:
        if _native.active:
            _native.track(self, "component_2")
        return self._component2

    @property
    def component_3(self) -> V3 | None:
        if _native.active:
            _native.track(self, "component_3")
        return self._component3

    @property
    def component_4(self) -> V4 | None:
        if _native.active:
            _native.track(self, "component_4")
        return self._component4

    @property
    def component_5(self) -> V5 | None:
        if _native.active:
            _native.track(self, "component_5")
        return self._component5

    def components(self) -> list[ComponentVMProto]:
        """Component slots in declaration order; ``None`` slots omitted.

        See ``AggregateVM1.components`` for the arity-independence rationale.
        """
        slots: tuple[ComponentVMProto | None, ...] = (
            self._component1,
            self._component2,
            self._component3,
            self._component4,
            self._component5,
        )
        return [c for c in slots if c is not None]

    @_aggregate_transaction
    def _on_construct(self) -> None:
        # A failed factory disposes the candidates built before it (#1324).
        built: list[ComponentVMProto] = []
        next1 = self._build_candidate(built, self._factory1)
        next2 = self._build_candidate(built, self._factory2)
        next3 = self._build_candidate(built, self._factory3)
        next4 = self._build_candidate(built, self._factory4)
        next5 = self._build_candidate(built, self._factory5)
        # On Reconstruct, dispose previous slot instances before overwriting
        # so their hub subscriptions and command Subjects don't leak.
        if not self._replace_slots(
            (
                "_component1",
                "_component2",
                "_component3",
                "_component4",
                "_component5",
            ),
            (next1, next2, next3, next4, next5),
        ):
            return

        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=True)
        )

    def _on_destruct(self) -> None:
        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=False)
        )

    def dispose(self) -> None:
        """Depth-first dispose (LIFE-013): each component slot first, then self.
        See AggregateVM1.dispose for the order while a hook runs on another
        thread."""
        self._dispose_aggregate_slots(
            ("_component1", "_component2", "_component3", "_component4", "_component5")
        )


# ---------------------------------------------------------------------------
# AggregateVM6
# ---------------------------------------------------------------------------


class AggregateVM6(Generic[V1, V2, V3, V4, V5, V6], _AggregateVMBase):
    """Arity-6 aggregate viewmodel. A fixed tuple of six heterogeneous component VMs.

    Added in spec 2.2.0 per ADR-0034.
    """

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1],
        component_2: Callable[[], V2],
        component_3: Callable[[], V3],
        component_4: Callable[[], V4],
        component_5: Callable[[], V5],
        component_6: Callable[[], V6],
    ) -> None: ...

    @overload
    @deprecated("factory1 to factory6 are deprecated; use component_1 to component_6 (#1593).")
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        factory1: Callable[[], V1],
        factory2: Callable[[], V2],
        factory3: Callable[[], V3],
        factory4: Callable[[], V4],
        factory5: Callable[[], V5],
        factory6: Callable[[], V6],
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        component_1: Callable[[], V1] | _Unset = UNSET,
        component_2: Callable[[], V2] | _Unset = UNSET,
        component_3: Callable[[], V3] | _Unset = UNSET,
        component_4: Callable[[], V4] | _Unset = UNSET,
        component_5: Callable[[], V5] | _Unset = UNSET,
        component_6: Callable[[], V6] | _Unset = UNSET,
        factory1: Callable[[], V1] | _Unset = UNSET,
        factory2: Callable[[], V2] | _Unset = UNSET,
        factory3: Callable[[], V3] | _Unset = UNSET,
        factory4: Callable[[], V4] | _Unset = UNSET,
        factory5: Callable[[], V5] | _Unset = UNSET,
        factory6: Callable[[], V6] | _Unset = UNSET,
    ) -> None:
        slot1 = resolve_required("AggregateVM6", "component_1", component_1, "factory1", factory1)
        slot2 = resolve_required("AggregateVM6", "component_2", component_2, "factory2", factory2)
        slot3 = resolve_required("AggregateVM6", "component_3", component_3, "factory3", factory3)
        slot4 = resolve_required("AggregateVM6", "component_4", component_4, "factory4", factory4)
        slot5 = resolve_required("AggregateVM6", "component_5", component_5, "factory5", factory5)
        slot6 = resolve_required("AggregateVM6", "component_6", component_6, "factory6", factory6)
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
        )
        self._factory1: Callable[[], V1] = slot1
        self._factory2: Callable[[], V2] = slot2
        self._factory3: Callable[[], V3] = slot3
        self._factory4: Callable[[], V4] = slot4
        self._factory5: Callable[[], V5] = slot5
        self._factory6: Callable[[], V6] = slot6
        self._component1: V1 | None = None
        self._component2: V2 | None = None
        self._component3: V3 | None = None
        self._component4: V4 | None = None
        self._component5: V5 | None = None
        self._component6: V6 | None = None

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.AGGREGATE

    @property
    def component_1(self) -> V1 | None:
        if _native.active:
            _native.track(self, "component_1")
        return self._component1

    @property
    def component_2(self) -> V2 | None:
        if _native.active:
            _native.track(self, "component_2")
        return self._component2

    @property
    def component_3(self) -> V3 | None:
        if _native.active:
            _native.track(self, "component_3")
        return self._component3

    @property
    def component_4(self) -> V4 | None:
        if _native.active:
            _native.track(self, "component_4")
        return self._component4

    @property
    def component_5(self) -> V5 | None:
        if _native.active:
            _native.track(self, "component_5")
        return self._component5

    @property
    def component_6(self) -> V6 | None:
        if _native.active:
            _native.track(self, "component_6")
        return self._component6

    def components(self) -> list[ComponentVMProto]:
        """Component slots in declaration order; ``None`` slots omitted.

        See ``AggregateVM1.components`` for the arity-independence rationale.
        """
        slots: tuple[ComponentVMProto | None, ...] = (
            self._component1,
            self._component2,
            self._component3,
            self._component4,
            self._component5,
            self._component6,
        )
        return [c for c in slots if c is not None]

    @_aggregate_transaction
    def _on_construct(self) -> None:
        # A failed factory disposes the candidates built before it (#1324).
        built: list[ComponentVMProto] = []
        next1 = self._build_candidate(built, self._factory1)
        next2 = self._build_candidate(built, self._factory2)
        next3 = self._build_candidate(built, self._factory3)
        next4 = self._build_candidate(built, self._factory4)
        next5 = self._build_candidate(built, self._factory5)
        next6 = self._build_candidate(built, self._factory6)
        # On Reconstruct, dispose previous slot instances before overwriting
        # so their hub subscriptions and command Subjects don't leak.
        if not self._replace_slots(
            (
                "_component1",
                "_component2",
                "_component3",
                "_component4",
                "_component5",
                "_component6",
            ),
            (next1, next2, next3, next4, next5, next6),
        ):
            return

        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=True)
        )

    def _on_destruct(self) -> None:
        self._complete_lifecycle_hook_after(
            self._transition_children(self.components(), construct=False)
        )

    def dispose(self) -> None:
        """Depth-first dispose (LIFE-013): each component slot first, then self.
        See AggregateVM1.dispose for the order while a hook runs on another
        thread."""
        self._dispose_aggregate_slots(
            (
                "_component1",
                "_component2",
                "_component3",
                "_component4",
                "_component5",
                "_component6",
            )
        )
