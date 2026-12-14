"""_ComponentVMBase — abstract base for all ComponentVM variants.

Manages:
- Status state machine (Construct / Destruct / Reconstruct / Dispose)
- Hub publishing (ConstructionStatusChangedMessage, PropertyChangedMessage)
- Built-in RelayCommands (select, deselect, select_next, select_previous, reconstruct)
- Selection predicates and delegation to parent
- INPC-equivalent: property_changed Observable

See spec/05-component-vm.md and spec/02-lifecycle.md.
"""

from __future__ import annotations

import threading
import weakref
from abc import ABC, abstractmethod
from collections import deque
from collections.abc import Callable, Iterable, Iterator
from concurrent.futures import Future
from contextlib import contextmanager
from typing import TYPE_CHECKING, Protocol, TypeVar

import reactivex as rx
from reactivex.abc import SchedulerBase
from reactivex.subject import Subject

from vmx._disposal_scope import _DisposalScope
from vmx._late_subscription import completes_after_dispose
from vmx._wait_for_graph import WAITS
from vmx.commands.relay_command import RelayCommand
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.lifecycle.status import ConstructionStatus
from vmx.lifecycle.transition_validator import require
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

if TYPE_CHECKING:
    from vmx.components.protocols import ComponentVMProto, ViewModelType


# Ownership tokens retain their child reservation through construction and
# commit/rollback. The coordinator serializes only non-blocking lock-set
# attempts; no thread may wait for a child identity while retaining it.
_OWNERSHIP_TRANSACTION_GATE = threading.RLock()


def _hold_ownership_identity(identity: _ComponentVMBase) -> bool:
    """Take one hold of *identity*'s ownership lock without waiting.

    The first hold records the calling thread as the lock's holder in the
    wait-for graph, so a thread that waits for the lock can see the cycle
    (spec/03 §4.1, #1155). The lock is recursive, so the count keeps the
    holder recorded until its last hold is released.
    """
    if not identity._ownership_lock.acquire(blocking=False):
        return False
    identity._ownership_holds += 1
    if identity._ownership_holds == 1:
        WAITS.acquire(identity._ownership_lock, threading.get_ident())
    return True


def _release_ownership_identity(identity: _ComponentVMBase) -> None:
    """Release one hold; the last one clears the holder before it wakes waiters."""
    identity._ownership_holds -= 1
    if identity._ownership_holds == 0:
        WAITS.release(identity._ownership_lock)
    identity._ownership_lock.release()


def _wait_for_ownership_identity(identity: _ComponentVMBase) -> None:
    """Wait until another thread releases *identity*'s ownership lock.

    The wait records an edge in the wait-for graph. When that edge would close
    a cycle, raise ``RuntimeError`` before any mutation instead of waiting
    (spec/03 §4.1, ADR-0172).
    """
    caller = threading.get_ident()
    if not WAITS.try_begin_wait(identity._ownership_lock, caller):
        raise RuntimeError(
            "ownership transaction is in progress on a thread that waits for this "
            "one; waiting would deadlock"
        )
    try:
        identity._ownership_lock.acquire()
        identity._ownership_lock.release()
    finally:
        WAITS.end_wait(caller)


def _acquire_ownership_identities(
    identities: Iterable[_ComponentVMBase],
) -> list[_ComponentVMBase]:
    """Acquire a complete identity set without hold-and-wait deadlocks."""
    ordered = sorted({id(identity): identity for identity in identities}.values(), key=id)
    while True:
        acquired: list[_ComponentVMBase] = []
        blocked: _ComponentVMBase | None = None
        with _OWNERSHIP_TRANSACTION_GATE:
            for identity in ordered:
                if _hold_ownership_identity(identity):
                    acquired.append(identity)
                else:
                    blocked = identity
                    break
            if blocked is None:
                return acquired
            for identity in reversed(acquired):
                _release_ownership_identity(identity)

        # Wait outside the coordinator and without retaining any child that
        # this call acquired. Once the blocker moves, retry the complete set
        # atomically.
        _wait_for_ownership_identity(blocked)


@contextmanager
def _ownership_reservation_batch(children: Iterable[_ComponentVMBase]) -> Iterator[None]:
    """Pre-acquire a multi-child identity set without waiting under the coordinator."""
    identities = _acquire_ownership_identities(child._ownership_identity for child in children)
    try:
        yield
    finally:
        for identity in reversed(identities):
            _release_ownership_identity(identity)


@contextmanager
def _exclusive_ownership_reservation_batch(
    children: Iterable[_ComponentVMBase],
) -> Iterator[None]:
    """Reserve identities and reject same-thread nested ownership mutations."""
    identities = _acquire_ownership_identities(child._ownership_identity for child in children)
    if any(identity._ownership_in_progress for identity in identities):
        for identity in reversed(identities):
            _release_ownership_identity(identity)
        raise RuntimeError("ownership transaction is already in progress")
    for identity in identities:
        identity._ownership_in_progress = True
    try:
        yield
    finally:
        for identity in identities:
            identity._ownership_in_progress = False
        for identity in reversed(identities):
            _release_ownership_identity(identity)


# Child-walk futures that ``_transition_children`` creates. Only these are
# cancelled when a hook abandons its deferral.
_CHILD_WALK_FUTURES: weakref.WeakSet[Future[None]] = weakref.WeakSet()


# The VMs whose construct or destruct hooks run on each thread, innermost
# last. The child-transition helper checks it, so a call from outside any
# construct or destruct hook raises before it starts a child (spec/02 §6.1,
# ADR-0162). A walk also records the innermost owner, so it stops once a
# foreign dispose() has disposed that owner (spec/02 §2.4, #1163).
_hook_scope = threading.local()


def _lifecycle_hook_owners() -> list[_ComponentVMBase]:
    owners: list[_ComponentVMBase] | None = getattr(_hook_scope, "owners", None)
    if owners is None:
        owners = []
        _hook_scope.owners = owners
    return owners


def _lifecycle_hook_is_running() -> bool:
    """True while a construct or destruct hook runs on the calling thread."""
    return bool(_lifecycle_hook_owners())


# The lock that guards every walk target (ADR-0255). It is a leaf lock: it is
# held only to read or write ``_walk_target``, and no lifecycle lock is taken
# while it is held, so the two cannot deadlock.
_WALK_TARGET_LOCK = threading.Lock()


def _claim_walk_target(owner: _ComponentVMBase, target: _ComponentVMBase) -> None:
    """Record that the walk of ``owner`` starts or joins ``target`` (ADR-0255).

    A walk cannot wait on itself. Before ``owner`` starts or joins ``target``,
    the walk targets reached from ``target`` are followed. When that chain
    leads back to ``owner``, the walk would wait on itself through other walks,
    so this raises ``RuntimeError`` and leaves ``owner`` without a target. The
    caller then starts and joins no child.
    """
    if target is owner:
        raise RuntimeError(f"a walk cannot transition its own view-model '{owner.name}'")
    with _WALK_TARGET_LOCK:
        owner._walk_target = target
        current: _ComponentVMBase | None = target
        while current is not None:
            if current is owner:
                owner._walk_target = None
                raise RuntimeError(
                    f"joining '{target.name}' would close a walk cycle through '{owner.name}'"
                )
            current = current._walk_target


def _release_walk_target(owner: _ComponentVMBase) -> None:
    """Clear the walk target of ``owner`` once its walk settled or ended (ADR-0255)."""
    with _WALK_TARGET_LOCK:
        owner._walk_target = None


# The per-thread selection-input scope (ADR-0242). A container membership
# transaction, and an aggregate slot replacement, enter it. While it is open, a
# child whose selection inputs changed is queued, not notified. The outermost
# scope on the thread emits the queue after every container lock is released,
# so no CanExecuteChanged subscriber runs under a membership gate (spec/06 §4.3).
_selection_scope = threading.local()


def _selection_depth() -> int:
    depth: int = getattr(_selection_scope, "depth", 0)
    return depth


def _enter_selection_scope() -> None:
    _selection_scope.depth = _selection_depth() + 1


def _leave_selection_scope() -> None:
    """Close one scope. The outermost close emits the queued children."""
    depth = _selection_depth()
    if depth > 0:
        depth -= 1
    _selection_scope.depth = depth
    if depth > 0:
        return
    pending: list[_ComponentVMBase] | None = getattr(_selection_scope, "pending", None)
    _selection_scope.pending = None
    if not pending:
        return
    first_error: BaseException | None = None
    for child in pending:
        try:
            child._emit_selection_inputs()
        except BaseException as error:
            if first_error is None:
                first_error = error
    if first_error is not None:
        raise first_error


def _queue_selection_inputs(child: _ComponentVMBase) -> None:
    """Queue a child for the open scope, or emit at once when no scope is open."""
    if _selection_depth() == 0:
        child._emit_selection_inputs()
        return
    pending: list[_ComponentVMBase] | None = getattr(_selection_scope, "pending", None)
    if pending is None:
        pending = []
        _selection_scope.pending = pending
    pending.append(child)


@contextmanager
def _selection_input_scope() -> Iterator[None]:
    """Hold a selection-input scope for the body (ADR-0242)."""
    _enter_selection_scope()
    try:
        yield
    finally:
        _leave_selection_scope()


@contextmanager
def _lifecycle_hook_scope(owner: _ComponentVMBase) -> Iterator[None]:
    owners = _lifecycle_hook_owners()
    owners.append(owner)
    try:
        yield
    finally:
        owners.pop()


class _Disposable(Protocol):
    def dispose(self) -> None: ...


# ``_own`` returns the argument's own type so an owned field can be assigned
# inline under ``mypy --strict`` (spec/02 §2.3).
_OwnedResourceT = TypeVar("_OwnedResourceT", bound="Callable[[], None] | _Disposable")

# ``_own_member`` returns the member's own type for inline field assignment
# (spec/02 §7.1).
_MemberT = TypeVar("_MemberT", bound="ComponentVMProto")


class _LifecyclePublication:
    """One admitted status publication drained without holding lifecycle state."""

    def __init__(
        self,
        status: ConstructionStatus | None = None,
        action: Callable[[], None] | None = None,
    ) -> None:
        self.status = status
        self.action = action
        self.error: BaseException | None = None
        self.completed = threading.Event()


class _LifecycleHookLease:
    """Atomic admission token for one active lifecycle hook."""

    def __init__(self) -> None:
        self.owner_thread = threading.get_ident()
        self.completed = threading.Event()
        self.deferred_disposal: Callable[[], None] | None = None
        # Set under the VM's lifecycle lock when the hook raises. The commit
        # step of the walk that this hook started reads it under the same
        # lock, so an abandoned walk never writes Constructed, even after a
        # later hook was admitted (ADR-0186, #1374).
        self.walk_abandoned = False


class _Completion(Protocol):
    def wait(self) -> object: ...


def _wait_for_lifecycle_owner(resource: object, completed: _Completion) -> bool:
    """Wait until *completed* is set, unless the wait would close a live cycle.

    *resource* is one hook lease or one lifecycle publication. Its owner, the
    hook's thread or the publication's drainer, is recorded in the shared
    wait-for graph, so a cycle through lifecycle, hub, membership and
    ownership waits is visible (spec/02 §2.4, spec/03 §4.1, ADR-0172). The
    owner releases the resource in the graph before it sets *completed*, so a
    finished hook or a delivered publication never counts in a later cycle
    check (#1182). Return False, without waiting, when the wait is refused.
    """
    caller = threading.get_ident()
    if not WAITS.try_begin_wait(resource, caller):
        return False
    try:
        completed.wait()
    finally:
        WAITS.end_wait(caller)
    return True


def _dispose_children(children: Iterable[_Disposable | None]) -> BaseException | None:
    """Dispose every child in order and return the first failure, if any."""
    first_error: BaseException | None = None
    for child in children:
        if child is None:
            continue
        try:
            child.dispose()
        except BaseException as error:
            if first_error is None:
                first_error = error
    return first_error


def _dispose_children_then_self(
    children: Iterable[_Disposable | None], dispose_self: Callable[[], None]
) -> None:
    """Finish a LIFE-013 cascade and then re-raise its first failure."""
    first_error = _dispose_children(children)

    try:
        dispose_self()
    except BaseException as error:
        if first_error is None:
            first_error = error

    if first_error is not None:
        raise first_error


# ---------------------------------------------------------------------------
# Internal parent interface (mirrors C# IParentCompositeVM)
# ---------------------------------------------------------------------------


class _ParentCompositeVM(ABC):
    """Minimal parent interface used by a child VM for selection delegation.

    Implemented by composite and group base classes. Not part of the public API.
    """

    @property
    @abstractmethod
    def owner(self) -> _ComponentVMBase: ...

    @property
    @abstractmethod
    def owner_parent(self) -> _ParentCompositeVM | None: ...

    @property
    @abstractmethod
    def current_child(self) -> object | None: ...

    @property
    def supports_child_selection(self) -> bool:
        """Whether a child of this parent can meaningfully be selected.

        ``True`` for composites (which own a Current slot); ``False`` for
        groups, whose children are peers with no selection slot. A child uses
        this to keep ``can_select`` honest — a group child reported
        ``can_select == True`` while ``select()`` was an inert no-op.
        """
        return True

    @abstractmethod
    def select_child(self, vm: _ComponentVMBase) -> None: ...

    @abstractmethod
    def deselect_child(self, vm: _ComponentVMBase) -> None: ...

    def _child_disposed(self, vm: _ComponentVMBase) -> None:  # noqa: B027
        """Called once after *vm* published Disposed from its own ``dispose()``.

        A composite clears ``current`` while *vm* is still current (spec/06
        §4.3 rule 9, ADR-0189). Other parents keep this no-op.
        """

    @abstractmethod
    def contains_child(self, vm: _ComponentVMBase) -> bool: ...

    @abstractmethod
    def detach_for_transfer(self, vm: _ComponentVMBase) -> _ParentTransfer: ...


class _ParentTransfer:
    """One-shot staged removal that can be committed or rolled back."""

    def __init__(self, commit: Callable[[], None], rollback: Callable[[], None]) -> None:
        self._commit = commit
        self._rollback = rollback
        self._finished = False

    def commit(self) -> None:
        if self._finished:
            raise RuntimeError("parent transfer is already finished")
        self._finished = True
        self._commit()

    def rollback(self) -> None:
        if self._finished:
            raise RuntimeError("parent transfer is already finished")
        self._finished = True
        self._rollback()


def _commit_parent_transfer(transfer: _ParentTransfer | None) -> BaseException | None:
    """Commit ownership, retaining a late failure until destination publication."""
    if transfer is None:
        return None
    try:
        transfer.commit()
    except BaseException as error:
        return error
    return None


def _begin_parent_transfer(
    child: _ComponentVMBase, destination: _ParentCompositeVM
) -> _ParentTransfer:
    """Validate exclusive ownership/cycles and stage any old-parent removal."""
    identity = child._ownership_identity
    _acquire_ownership_identities((identity,))
    if identity._ownership_in_progress:
        _release_ownership_identity(identity)
        raise RuntimeError(f"Cannot transfer {child.name!r}: ownership transaction is in progress")
    identity._ownership_in_progress = True
    try:
        if destination.contains_child(child):
            raise ValueError(
                f"Cannot add {child.name!r}: destination already contains that identity"
            )

        cursor: _ParentCompositeVM | None = destination
        while cursor is not None:
            if cursor.owner._ownership_identity is identity:
                raise ValueError(
                    f"Cannot add {child.name!r}: operation would create a parent cycle"
                )
            cursor = cursor.owner_parent

        ownership_parent = child._ownership_parent
        staged = None if ownership_parent is None else ownership_parent.detach_for_transfer(child)
    except BaseException:
        identity._ownership_in_progress = False
        _release_ownership_identity(identity)
        raise

    def finish(commit: bool) -> None:
        try:
            if staged is not None:
                (staged.commit if commit else staged.rollback)()
        finally:
            identity._ownership_in_progress = False
            _release_ownership_identity(identity)

    return _ParentTransfer(lambda: finish(True), lambda: finish(False))


# ---------------------------------------------------------------------------
# _ComponentVMBase
# ---------------------------------------------------------------------------


class ComponentVMBase(ABC, _DisposalScope):
    """Abstract base class for all ComponentVM variants.

    Subclasses must implement the ``type`` property (returns ViewModelType) and
    may override ``_on_construct`` / ``_on_destruct`` / ``_on_dispose`` to layer
    container-specific behaviour onto the lifecycle. Do NOT instantiate
    directly — use a builder.
    """

    # The view-model that this VM's child-transition walk is starting or
    # joining (ADR-0255). Read and written under _WALK_TARGET_LOCK only.
    _walk_target: _ComponentVMBase | None = None

    # ── Constructor ──────────────────────────────────────────────────────────
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        background: bool = False,
    ) -> None:
        self._name: str = name
        self._hint: str = hint
        self._hub: MessageHubProto[Message] = hub
        self._dispatcher: Dispatcher = dispatcher
        self._on_construct_cb: Callable[[], None] | None = on_construct
        self._on_destruct_cb: Callable[[], None] | None = on_destruct
        self._background: bool = background
        self._owned_resources: list[Callable[[], None] | _Disposable] = []
        # Member VMs that ``dispose()`` disposes depth-first, in registration
        # order. With no foreign hook running, they reach Disposed before this
        # VM publishes Disposed; a foreign dispose publishes Disposed first and
        # disposes them after the hook releases its lease (spec/02 §7.1).
        self._owned_members: list[_Disposable] = []
        # Set when disposal starts; a later registration is disposed at once.
        self._members_released: bool = False
        # Set from dispose() entry until the member cascade and the terminal
        # publication finished. Any further dispose(), re-entrant or from
        # another thread, returns at once; the first call finishes the work.
        self._member_disposal_active: bool = False

        # ── Lifecycle state ──────────────────────────────────────────────────
        self._status: ConstructionStatus = ConstructionStatus.DESTRUCTED
        self._in_flight: bool = False
        self._lifecycle_waiters: list[Future[None]] = []
        self._deferred_lifecycle_future: Future[None] | None = None
        # Set only by a container's commit step: its Constructed state is
        # committed, but the Constructed status is not yet published (spec/06
        # §5.1). Cleared under the lifecycle lock when any publication starts.
        self._construct_publication_pending = False
        self._active_hook_lease: _LifecycleHookLease | None = None
        # Set when the inline dispose cascade starts: a container disposes its
        # children, or a leaf its members, ahead of its own terminal
        # transition. No lifecycle hook is admitted, a new construct, destruct
        # or reconstruct raises the Disposed error, and no status other than
        # Disposed commits until the cascade ends (spec/02 §7.2, ADR-0175).
        self._hook_admission_closed: bool = False
        # Set when disposal starts, before a container disposes its children.
        # The deferred child walk is then cancelled and publishes neither its
        # success nor its rollback status (#755). A commit after a hook is
        # dropped the same way (#1167).
        self._child_transition_abandoned: bool = False
        # The deferred completion this VM waits for, so disposal can abandon it.
        self._pending_deferred_future: Future[None] | None = None

        # Serializes every lifecycle state transition — the ``_status`` RMW, the
        # hub publish, and the status-trigger emission inside ``_set_status`` —
        # against ``dispose()``. A background completion (construct/destruct
        # dispatched on the background scheduler) therefore cannot interleave with
        # disposal: it observes the terminal Disposed state under the lock and
        # aborts instead of resurrecting the VM, publishing a post-dispose status
        # message, or calling ``on_next`` on a disposed Subject (VMX-004; spec/02
        # invariant 3 — Disposed is terminal). Reentrant so a re-entrant lifecycle
        # call from a same-thread subscriber cannot self-deadlock.
        self._lifecycle_lock = threading.RLock()
        self._lifecycle_publications: deque[_LifecyclePublication] = deque()
        self._lifecycle_drainer_thread: int | None = None
        self._terminal_publication_pending = False

        # ── Selection state ──────────────────────────────────────────────────
        self._is_current: bool = False
        self._parent: _ParentCompositeVM | None = None
        # A child owns its membership transaction from preflight through
        # commit/rollback. The recursive lock serializes competing threads;
        # the flag rejects same-thread reparenting from an auto-construct hook.
        self._ownership_lock = threading.RLock()
        self._ownership_holds = 0
        self._ownership_in_progress = False

        # ── property_changed subject ────────────────────────────────────────
        # Mimics INotifyPropertyChanged — emits property name strings.
        self._property_changed_subject: Subject[str] = Subject()
        self._trigger_disposed: bool = False
        self._active_property_notifications: int = 0
        self._property_notification_teardown_pending: bool = False

        # ── Status-change trigger (drives command CanExecute re-eval) ────────
        self._status_trigger: Subject[None] = Subject()
        # ── Selection-input trigger (ADR-0242) ───────────────────────────────
        # Fires when IsCurrent or the Parent link changes. Only the select and
        # deselect commands subscribe to it, next to the status trigger.
        self._selection_trigger: Subject[None] = Subject()

        # ── Built-in commands (lazily built on first access) ─────────────────
        # Building all five RelayCommands eagerly here allocated five commands
        # plus five status-trigger subscriptions per VM, four of which are
        # permanently inert on a leaf VM (no parent → can_select/can_deselect
        # are False; select_next/select_previous are hardcoded False).  They are
        # now constructed on first property access and cached, so a VM whose
        # navigation commands are never bound pays nothing (VMX-018).  The
        # status-trigger wiring is preserved so a bound command's
        # can_execute_changed still fires on lifecycle transitions (VMX-104).
        self._select_command: RelayCommand | None = None
        self._deselect_command: RelayCommand | None = None
        self._select_next_command: RelayCommand | None = None
        self._select_previous_command: RelayCommand | None = None
        self._reconstruct_command: RelayCommand | None = None

    # ── Identity (read-only) ─────────────────────────────────────────────────
    @property
    def name(self) -> str:
        """Human-readable identifier; immutable post-construction."""
        return self._name

    @property
    def hint(self) -> str:
        """Optional descriptive hint; immutable post-construction."""
        return self._hint

    @property
    def hub(self) -> MessageHubProto[Message]:
        """Injected shared message hub; the VM does not own its lifetime."""
        return self._hub

    @property
    @abstractmethod
    def type(self) -> ViewModelType: ...

    # ── Status / IsConstructed ───────────────────────────────────────────────
    @property
    def status(self) -> ConstructionStatus:
        """Current lifecycle state."""
        return self._status

    @property
    def is_constructed(self) -> bool:
        """True when Status == Constructed (invariant per spec/02-lifecycle.md)."""
        return self._status == ConstructionStatus.CONSTRUCTED

    # ── IsCurrent / Parent ───────────────────────────────────────────────────
    @property
    def is_current(self) -> bool:
        """True when this VM is the current selection of its parent."""
        return self._is_current

    def _commit_is_current(self, value: bool) -> bool:
        """Commit the current flag without invoking consumer notification code."""
        # Post-dispose guard: spec/02 invariant 3 — Disposed is terminal. A
        # selection change on an already-disposed VM publishes nothing (no
        # property_changed emit, no hub PropertyChangedMessage), mirroring Swift
        # (VMX-006). Only a change to False still sets the flag, when the
        # composite stops making this VM current (ADR-0189). Reads the
        # terminal state under the same lock the lifecycle-race guards use.
        if self._is_disposed():
            if not value:
                self._is_current = False
            return False
        if self._is_current == value:
            return False
        self._is_current = value
        return True

    def _publish_is_current(self) -> None:
        """Publish a current-flag commit after container coordination is released."""
        try:
            self._notify_property_changed("is_current")
        finally:
            self._raise_selection_inputs_changed()

    def _set_parent(self, parent: _ParentCompositeVM | None) -> None:
        """Called by CompositeVMBase when this child is added/removed.

        A link that changes re-raises CanExecuteChanged of select and deselect
        (ADR-0242). The link emits no PropertyChangedMessage (spec/05 §6.1).
        """
        if self._parent is parent:
            return
        self._parent = parent
        self._raise_selection_inputs_changed()

    def _raise_selection_inputs_changed(self) -> None:
        """Queue the re-raise of CanExecuteChanged of select and deselect (ADR-0242).

        The notification is emitted when the outermost selection-input scope on
        this thread closes, after every container lock is released, or at once
        when no scope is open.
        """
        _queue_selection_inputs(self)

    def _emit_selection_inputs(self) -> None:
        """Emit the select and deselect notification (ADR-0242).

        Skipped once the terminal publication has finished. The selection subject
        is completed at teardown and never disposed, so an emission that races
        teardown is a silent no-op rather than a disposed-subject fault.
        """
        if not self._trigger_disposed:
            self._selection_trigger.on_next(None)

    @property
    def _ownership_identity(self) -> _ComponentVMBase:
        """Canonical component shared by every forwarding alias."""
        return self

    @property
    def _ownership_parent(self) -> _ParentCompositeVM | None:
        """Parent consulted by ownership transfer preflight."""
        return self._parent

    # ── property_changed observable ──────────────────────────────────────────
    @property
    def property_changed(self) -> rx.Observable[str]:
        """Observable that emits property name strings when properties change.

        Equivalent to .NET INotifyPropertyChanged — subscribers receive the
        property name (snake_case) on each change.

        The backing :class:`~reactivex.subject.Subject` is sealed behind
        ``as_observable`` so external subscribers cannot ``on_next``/``dispose``
        the internal stream and corrupt other subscribers.
        """
        return completes_after_dispose(self._property_changed_subject)

    def _raise_property_changed(self, property_name: str) -> None:
        """Emit *property_name* only on the VM-local property_changed subject."""
        if not self._trigger_disposed:
            self._property_changed_subject.on_next(property_name)

    def _notify_property_changed(self, property_name: str) -> None:
        """Publish one hub message, then one VM-local property notification."""
        with self._lifecycle_lock:
            if self._status == ConstructionStatus.DISPOSED or self._trigger_disposed:
                return
            self._active_property_notifications += 1
        first_error: BaseException | None = None
        try:
            self._hub.send(PropertyChangedMessage.create(self, self._name, property_name))
        except BaseException as error:
            if first_error is None:
                first_error = error
        # This call was admitted before disposal. Its local half must still run
        # if a hub observer disposes the VM re-entrantly.
        try:
            self._property_changed_subject.on_next(property_name)
        except BaseException as error:
            if first_error is None:
                first_error = error
        with self._lifecycle_lock:
            self._active_property_notifications -= 1
            if (
                self._active_property_notifications == 0
                and self._property_notification_teardown_pending
            ):
                self._property_notification_teardown_pending = False
                for step in (
                    self._property_changed_subject.on_completed,
                    self._property_changed_subject.dispose,
                ):
                    try:
                        step()
                    except BaseException as error:
                        if first_error is None:
                            first_error = error
        if first_error is not None:
            raise first_error

    # ── Built-in commands (lazily built + cached — VMX-018) ──────────────────
    def _build_command(
        self,
        predicate: Callable[[], bool],
        task: Callable[[], None],
        *,
        selection_inputs: bool = False,
    ) -> RelayCommand:
        """Build a built-in RelayCommand, wiring the status trigger when live.

        The status trigger re-fires ``can_execute_changed`` on every lifecycle
        transition.  After the VM is disposed the trigger Subject is
        completed/disposed, so a command built post-dispose is built without it
        rather than subscribing to a disposed Subject.  ``selection_inputs``
        adds the selection trigger for select and deselect (ADR-0242).
        """
        builder = RelayCommand.builder().predicate(predicate).task(task)
        if not self._trigger_disposed:
            trigger_obs: rx.Observable[object] = self._status_trigger
            builder = builder.triggers(trigger_obs)
            if selection_inputs:
                selection_obs: rx.Observable[object] = self._selection_trigger
                builder = builder.triggers(selection_obs)
        return builder.build()

    @property
    def select_command(self) -> RelayCommand:
        if self._select_command is None:
            self._select_command = self._build_command(
                self.can_select, self.select, selection_inputs=True
            )
        return self._select_command

    @property
    def deselect_command(self) -> RelayCommand:
        if self._deselect_command is None:
            self._deselect_command = self._build_command(
                self.can_deselect, self.deselect, selection_inputs=True
            )
        return self._deselect_command

    @property
    def select_next_command(self) -> RelayCommand:
        if self._select_next_command is None:
            self._select_next_command = self._build_command(
                self._can_select_next, self._select_next
            )
        return self._select_next_command

    @property
    def select_previous_command(self) -> RelayCommand:
        if self._select_previous_command is None:
            self._select_previous_command = self._build_command(
                self._can_select_previous, self._select_previous
            )
        return self._select_previous_command

    @property
    def reconstruct_command(self) -> RelayCommand:
        if self._reconstruct_command is None:
            self._reconstruct_command = self._build_command(self.can_reconstruct, self.reconstruct)
        return self._reconstruct_command

    # ── Lifecycle: can_* predicates ──────────────────────────────────────────
    def can_construct(self) -> bool:
        """True iff Status ∈ {Destructed, Constructed} and no publication is pending."""
        return not self._construct_publication_pending and self._status in (
            ConstructionStatus.DESTRUCTED,
            ConstructionStatus.CONSTRUCTED,
        )

    def can_destruct(self) -> bool:
        """True iff Status ∈ {Constructed, Destructed} and no publication is pending."""
        return not self._construct_publication_pending and self._status in (
            ConstructionStatus.CONSTRUCTED,
            ConstructionStatus.DESTRUCTED,
        )

    def can_reconstruct(self) -> bool:
        """True iff Status == Constructed and no publication is pending."""
        return (
            not self._construct_publication_pending
            and self._status == ConstructionStatus.CONSTRUCTED
        )

    # ── Lifecycle: construct ─────────────────────────────────────────────────
    def construct(self) -> None:
        """Transitions Destructed → Constructing → Constructed.

        Idempotent from Constructed (no-op, no message emitted).
        """
        with self._lifecycle_lock:
            self._refuse_during_inline_cascade_locked("construct")
            # Idempotent: already Constructed → no-op (no message). A committed
            # Constructed whose publication is pending is still in flight.
            if self._status == ConstructionStatus.CONSTRUCTED:
                if self._construct_publication_pending:
                    raise StatusTransitionError(self._status, "construct")
                return

            # Validate transition (raises StatusTransitionError for illegal states).
            require(self._status, "construct")

            # Concurrency guard.
            if self._in_flight:
                raise StatusTransitionError(self._status, "construct")
            self._in_flight = True

        try:
            admitted = self._set_status(ConstructionStatus.CONSTRUCTING)
        except BaseException as error:
            self._restore_status_after_publication_failure(ConstructionStatus.DESTRUCTED)
            self._fail_in_flight(error)
            raise
        if not admitted:
            self._clear_in_flight()
            return

        if self._background:
            # Emit Constructing synchronously so subscribers immediately see
            # the transition starting, then schedule work on background.
            def _bg_construct(scheduler: SchedulerBase, state: object | None) -> None:
                # dispose() may have run between scheduling and execution.
                # Re-check the terminal state under the lock and abort if disposed
                # (spec/02 invariant 3): no _on_construct(), no marshalled emission.
                if self._is_disposed():
                    self._clear_in_flight()
                    return

                try:
                    if not self._invoke_lifecycle_hook(
                        self._on_construct, ConstructionStatus.CONSTRUCTING
                    ):
                        self._clear_in_flight()
                        return
                except BaseException:
                    # VMX-007: a throwing background construct hook must not wedge
                    # the VM in the transient Constructing state. Roll _status back
                    # to the prior settled state (Destructed) — marshalled onto the
                    # foreground per VMX-025 and re-checking Disposed under the lock
                    # inside _set_status — and clear the in-flight guard so the VM is
                    # recoverable, then re-raise. Under the immediate dispatcher the
                    # rollback runs inline and the exception surfaces to the caller;
                    # on a real background scheduler it is unobserved on the pool
                    # thread (delivering it to an awaiter is tracked by VMX-049).
                    def _fg_rollback(_scheduler: SchedulerBase, _state: object | None) -> None:
                        try:
                            self._set_status(ConstructionStatus.DESTRUCTED, unless_abandoned=True)
                        finally:
                            self._clear_in_flight()

                    self._dispatcher.foreground.schedule(_fg_rollback)
                    raise

                deferred = self._take_deferred_lifecycle_future()
                if deferred is not None:
                    self._complete_deferred_lifecycle(
                        deferred,
                        success=ConstructionStatus.CONSTRUCTED,
                        rollback=ConstructionStatus.DESTRUCTED,
                    )
                    return

                # VMX-025: marshal the terminal Constructed emission onto the
                # foreground scheduler so subscribers observe the status change on
                # the foreground (UI) thread, not the background (pool) thread.
                # _set_status re-checks DISPOSED under the lock, so a dispose()
                # landing before this marshalled emission runs still aborts the
                # transition — no resurrection, no post-dispose publish, no on_next
                # on a disposed Subject (VMX-004).
                def _fg_construct(_scheduler: SchedulerBase, _state: object | None) -> None:
                    try:
                        self._set_status(ConstructionStatus.CONSTRUCTED, unless_abandoned=True)
                    finally:
                        self._clear_in_flight()

                self._dispatcher.foreground.schedule(_fg_construct)

            self._dispatcher.background.schedule(_bg_construct)
        else:
            completion_deferred = False
            try:
                if self._is_disposed():
                    return
                try:
                    if not self._invoke_lifecycle_hook(
                        self._on_construct, ConstructionStatus.CONSTRUCTING
                    ):
                        return
                except BaseException:
                    # VMX-007: roll _status back to the prior settled state
                    # (Destructed) under the same lock _set_status uses, then
                    # re-raise so the caller sees the original failure. The VM is
                    # left recoverable instead of wedged in Constructing.
                    self._set_status(ConstructionStatus.DESTRUCTED, unless_abandoned=True)
                    raise
                deferred = self._take_deferred_lifecycle_future()
                if deferred is not None:
                    completion_deferred = True
                    self._complete_deferred_lifecycle(
                        deferred,
                        success=ConstructionStatus.CONSTRUCTED,
                        rollback=ConstructionStatus.DESTRUCTED,
                    )
                    return
                # A dispose() whose inline cascade started after the hook
                # returned drops this commit (spec/02 §7.2, #1167).
                self._set_status(ConstructionStatus.CONSTRUCTED, unless_abandoned=True)
            finally:
                if not completion_deferred:
                    self._clear_in_flight()

    # ── Lifecycle: destruct ──────────────────────────────────────────────────
    def destruct(self) -> None:
        """Transitions Constructed → Destructing → Destructed.

        Idempotent from Destructed (no-op, no message emitted).
        """
        with self._lifecycle_lock:
            self._refuse_during_inline_cascade_locked("destruct")
            if self._status == ConstructionStatus.DESTRUCTED:
                return

            require(self._status, "destruct")

            if self._in_flight:
                raise StatusTransitionError(self._status, "destruct")
            self._in_flight = True

        try:
            admitted = self._set_status(ConstructionStatus.DESTRUCTING)
        except BaseException as error:
            self._restore_status_after_publication_failure(ConstructionStatus.CONSTRUCTED)
            self._fail_in_flight(error)
            raise
        if not admitted:
            self._clear_in_flight()
            return

        if self._background:

            def _bg_destruct(scheduler: SchedulerBase, state: object | None) -> None:
                # dispose() may have run between scheduling and execution.
                # Re-check the terminal state under the lock and abort if disposed
                # (spec/02 invariant 3): no _on_destruct(), no marshalled emission.
                if self._is_disposed():
                    self._clear_in_flight()
                    return

                try:
                    if not self._invoke_lifecycle_hook(
                        self._on_destruct, ConstructionStatus.DESTRUCTING
                    ):
                        self._clear_in_flight()
                        return
                except BaseException:
                    # VMX-007: a throwing background destruct hook must not wedge
                    # the VM in the transient Destructing state. Roll _status back
                    # to the prior settled state (Constructed) — marshalled onto the
                    # foreground per VMX-025 and re-checking Disposed under the lock
                    # inside _set_status — and clear the in-flight guard so the VM is
                    # recoverable, then re-raise (unobserved on a real pool thread;
                    # VMX-049 tracks delivering it to an awaiter).
                    def _fg_rollback(_scheduler: SchedulerBase, _state: object | None) -> None:
                        try:
                            self._set_status(ConstructionStatus.CONSTRUCTED, unless_abandoned=True)
                        finally:
                            self._clear_in_flight()

                    self._dispatcher.foreground.schedule(_fg_rollback)
                    raise

                deferred = self._take_deferred_lifecycle_future()
                if deferred is not None:
                    self._complete_deferred_lifecycle(
                        deferred,
                        success=ConstructionStatus.DESTRUCTED,
                        rollback=ConstructionStatus.CONSTRUCTED,
                    )
                    return

                # VMX-025: marshal the terminal Destructed emission onto the
                # foreground scheduler so subscribers observe the status change on
                # the foreground (UI) thread, not the background (pool) thread.
                # _set_status re-checks DISPOSED under the lock, so a dispose()
                # landing before this marshalled emission runs still aborts the
                # transition — no resurrection, no post-dispose publish, no on_next
                # on a disposed Subject (VMX-004).
                def _fg_destruct(_scheduler: SchedulerBase, _state: object | None) -> None:
                    try:
                        self._set_status(ConstructionStatus.DESTRUCTED, unless_abandoned=True)
                    finally:
                        self._clear_in_flight()

                self._dispatcher.foreground.schedule(_fg_destruct)

            self._dispatcher.background.schedule(_bg_destruct)
        else:
            completion_deferred = False
            try:
                if self._is_disposed():
                    return
                try:
                    if not self._invoke_lifecycle_hook(
                        self._on_destruct, ConstructionStatus.DESTRUCTING
                    ):
                        return
                except BaseException:
                    # VMX-007: roll _status back to the prior settled state
                    # (Constructed) under the lock, then re-raise. The VM is left
                    # recoverable instead of wedged in Destructing.
                    self._set_status(ConstructionStatus.CONSTRUCTED, unless_abandoned=True)
                    raise
                deferred = self._take_deferred_lifecycle_future()
                if deferred is not None:
                    completion_deferred = True
                    self._complete_deferred_lifecycle(
                        deferred,
                        success=ConstructionStatus.DESTRUCTED,
                        rollback=ConstructionStatus.CONSTRUCTED,
                    )
                    return
                self._set_status(ConstructionStatus.DESTRUCTED, unless_abandoned=True)
            finally:
                if not completion_deferred:
                    self._clear_in_flight()

    # ── Lifecycle: reconstruct ───────────────────────────────────────────────
    def reconstruct(self) -> None:
        """Destructs then re-constructs this VM atomically.

        Emits four messages: Destructing, Destructed, Constructing, Constructed.
        """
        with self._lifecycle_lock:
            self._refuse_during_inline_cascade_locked("reconstruct")
            require(self._status, "reconstruct")

            if self._in_flight:
                raise StatusTransitionError(self._status, "reconstruct")
            self._in_flight = True

        # Destruct phase. Publication must happen after releasing the state
        # lock so opposing lifecycle observers cannot retain two VM locks.
        try:
            admitted = self._set_status(ConstructionStatus.DESTRUCTING)
        except BaseException as error:
            self._restore_status_after_publication_failure(ConstructionStatus.CONSTRUCTED)
            self._fail_in_flight(error)
            raise
        if not admitted:
            self._clear_in_flight()
            return

        completion_deferred = False
        try:
            if self._is_disposed():
                return
            try:
                if not self._invoke_lifecycle_hook(
                    self._on_destruct, ConstructionStatus.DESTRUCTING
                ):
                    return
            except BaseException:
                # VMX-007: a failed destruct phase rolls back to Constructed
                # (the state reconstruct started from) so the VM stays recoverable.
                self._set_status(ConstructionStatus.CONSTRUCTED, unless_abandoned=True)
                raise
            deferred_destruct = self._take_deferred_lifecycle_future()
            if deferred_destruct is not None:
                completion_deferred = True
                self._continue_reconstruct_after_deferred_destruct(deferred_destruct)
                return

            completion_deferred = self._continue_reconstruct_with_construct_phase()
        finally:
            if not completion_deferred:
                self._clear_in_flight()

    def _continue_reconstruct_with_construct_phase(self) -> bool:
        # Once disposal started, the destruct phase commits nothing and the
        # construct phase does not start (spec/02 §7.2, ADR-0175).
        if not self._set_status(ConstructionStatus.DESTRUCTED, unless_abandoned=True):
            return False
        try:
            admitted = self._set_status(ConstructionStatus.CONSTRUCTING, unless_abandoned=True)
        except BaseException as error:
            self._restore_status_after_publication_failure(ConstructionStatus.DESTRUCTED)
            self._fail_in_flight(error)
            raise
        if not admitted or self._is_disposed():
            return False
        try:
            if not self._invoke_lifecycle_hook(self._on_construct, ConstructionStatus.CONSTRUCTING):
                return False
        except BaseException:
            self._set_status(ConstructionStatus.DESTRUCTED, unless_abandoned=True)
            raise

        deferred_construct = self._take_deferred_lifecycle_future()
        if deferred_construct is not None:
            self._complete_deferred_lifecycle(
                deferred_construct,
                success=ConstructionStatus.CONSTRUCTED,
                rollback=ConstructionStatus.DESTRUCTED,
            )
            return True

        self._set_status(ConstructionStatus.CONSTRUCTED, unless_abandoned=True)
        return False

    def _continue_reconstruct_after_deferred_destruct(self, future: Future[None]) -> None:
        def settled(completed: Future[None]) -> None:
            def resume(_scheduler: SchedulerBase, _state: object | None) -> None:
                if not self._take_deferred_completion(completed) or self._is_disposed():
                    self._clear_in_flight()
                    return
                try:
                    completed.result()
                except BaseException:
                    self._set_status(ConstructionStatus.CONSTRUCTED, unless_abandoned=True)
                    self._clear_in_flight()
                    return

                try:
                    if not self._continue_reconstruct_with_construct_phase():
                        self._clear_in_flight()
                except BaseException:
                    self._clear_in_flight()

            self._dispatcher.foreground.schedule(resume)

        self._await_deferred_completion(future, settled)

    # ── Lifecycle: dispose ───────────────────────────────────────────────────
    def dispose(self) -> None:
        """Transition to Disposed from any state. Terminal; idempotent.

        Disposes the members registered with :meth:`_own_member` in
        registration order (spec/02 §7.1). With no construct or destruct hook
        of this VM running on another thread, every member reaches Disposed
        before this VM publishes Disposed. For a foreign dispose, this VM
        publishes Disposed first, waits for the hook or defers to its
        completion (ADR-0126), and then disposes the members before
        ``_on_dispose`` (LIFE-015, ADR-0179). Then disposes
        commands and completes the status trigger / property_changed subjects.
        """
        self._dispose_at_hook_boundary(None)

    def _dispose_with_children(self, children: Iterable[_Disposable | None]) -> None:
        """Dispose a container's children (LIFE-013), then this VM, at the
        same admitted-hook boundary as :meth:`dispose` (LIFE-015).

        With no foreign hook running, hook admission closes and the children
        are disposed before this VM publishes Disposed. A foreign dispose of a
        VM whose hook is admitted publishes Disposed, then waits for the hook's
        lease (or, when the wait would close a cycle, defers to it) before the
        cascade and the remaining cleanup run. The caller must hold no lock
        that the hook may need.
        """
        snapshot = tuple(children)
        self._dispose_at_hook_boundary(lambda: _dispose_children(snapshot))

    def _dispose_with_children_from(
        self, children: Callable[[], Iterable[_Disposable | None]]
    ) -> None:
        """Like :meth:`_dispose_with_children`, but read the children only
        when the cascade starts.

        A fixed aggregate reads its slots under its own lock at that point. The
        cascade then disposes the slots that an admitted hook committed.
        """
        self._dispose_at_hook_boundary(lambda: _dispose_children(tuple(children())))

    def _dispose_at_hook_boundary(
        self,
        cascade: Callable[[], BaseException | None] | None,
        *,
        resume: bool = False,
    ) -> None:
        # A pending child walk is abandoned before any child is disposed, so a
        # child reaching Disposed does not roll this VM back first (#755).
        self._abandon_child_transition()
        first_error: BaseException | None = None

        def attempt(action: Callable[[], None]) -> None:
            nonlocal first_error
            try:
                action()
            except BaseException as error:
                if first_error is None:
                    first_error = error

        with self._lifecycle_lock:
            # While the member cascade runs, any further dispose() (re-entrant
            # or from another thread) returns at once: the first call finishes
            # the teardown (spec/02 §7.1). ``resume`` is that first call.
            if self._status == ConstructionStatus.DISPOSED or (
                self._member_disposal_active and not resume
            ):
                return

            # From here on a new member is disposed at registration, also
            # while a container disposes its own children (spec/02 §7.1).
            self._members_released = True
            if self._owned_members and not resume:
                # The members join the cascade, after a container's own
                # children, at the same admitted-hook boundary (LIFE-015).
                self._member_disposal_active = True
                cascade = self._with_member_cascade(cascade)

            hook_lease = self._active_hook_lease
            cascade_first = cascade is not None and (
                hook_lease is None or hook_lease.owner_thread == threading.get_ident()
            )
            if cascade_first:
                # No foreign hook is running, and none may start while the
                # children are disposed: the cascade keeps its depth-first
                # order ahead of this VM's terminal publication.
                self._hook_admission_closed = True
            else:
                # Terminal notification is best-effort: an observer failure must
                # not prevent the remaining channels or mandatory cleanup from
                # running.
                self._status = ConstructionStatus.DISPOSED
                self._construct_publication_pending = False
                publication, should_drain = self._enqueue_lifecycle_publication_locked(
                    ConstructionStatus.DISPOSED
                )
                self._terminal_publication_pending = True
                waiters = self._take_lifecycle_waiters_locked()
                _waiter_publication, waiter_should_drain = self._enqueue_waiter_completion_locked(
                    waiters
                )
                should_drain |= waiter_should_drain

        if cascade_first and cascade is not None:
            cascade_error = cascade()
            try:
                self._dispose_at_hook_boundary(None, resume=True)
            except BaseException as error:
                if cascade_error is None:
                    cascade_error = error
            finally:
                with self._lifecycle_lock:
                    self._member_disposal_active = False
            if cascade_error is not None:
                raise cascade_error
            return

        attempt(lambda: self._await_lifecycle_publication(publication, should_drain))
        # After Disposed is published, in both disposal orders, a composite
        # parent clears this VM as current before dispose() returns (spec/06
        # §4.3 rule 9, ADR-0189). The parent skips the clear during its own
        # dispose cascade.
        parent = self._parent
        if parent is not None:
            attempt(lambda: parent._child_disposed(self))

        def finish_disposal() -> None:
            nonlocal first_error
            # A container reaches its child cascade only after the admitted
            # foreign hook released its lease (LIFE-013 within LIFE-015).
            if cascade is not None:
                cascade_error = cascade()
                if first_error is None:
                    first_error = cascade_error
            attempt(self._on_dispose)
            attempt(self._dispose_owned_resources)

            with self._lifecycle_lock:
                teardown, finish_should_drain = self._enqueue_lifecycle_action_locked(
                    self._finish_terminal_publication
                )
            attempt(lambda: self._await_lifecycle_publication(teardown, finish_should_drain))

            # Only commands that were actually accessed (lazily built — VMX-018)
            # need disposal; un-built slots are still None.
            for command in (
                self._select_command,
                self._deselect_command,
                self._select_next_command,
                self._select_previous_command,
                self._reconstruct_command,
            ):
                if command is not None:
                    attempt(command.dispose)

            if first_error is not None:
                raise first_error

        if (
            hook_lease is not None
            and hook_lease.owner_thread != threading.get_ident()
            and not _wait_for_lifecycle_owner(hook_lease, hook_lease.completed)
        ):
            # The wait would close a live cycle: the hook's thread runs the
            # terminal cleanup when the hook finishes (ADR-0126).
            with self._lifecycle_lock:
                if self._active_hook_lease is hook_lease:
                    hook_lease.deferred_disposal = finish_disposal
                    return
        finish_disposal()

    def _with_member_cascade(
        self, children: Callable[[], BaseException | None] | None
    ) -> Callable[[], BaseException | None]:
        """Extend a dispose cascade with the registered members.

        The container's children go first, then the members in registration
        order. Every member is attempted; the first failure is kept
        (ADR-0108).
        """

        def cascade() -> BaseException | None:
            first_error = children() if children is not None else None
            with self._lifecycle_lock:
                members = self._owned_members
                self._owned_members = []
            member_error = _dispose_children(members)
            return first_error if first_error is not None else member_error

        return cascade

    # ── Selection predicates ─────────────────────────────────────────────────
    def can_select(self) -> bool:
        """True iff parent supports selection, this is not current, and Constructed.

        A parent that owns no selection slot (e.g. a group — see
        ``supports_child_selection``) yields ``False`` so the inherited
        ``select_command`` is not enabled-but-inert.
        """
        return (
            self._parent is not None
            and self._parent.supports_child_selection
            and self._parent.current_child is not self
            and self._status == ConstructionStatus.CONSTRUCTED
        )

    def select(self) -> None:
        """Select this VM in its parent composite (a no-op once disposed).

        A refusal by the parent changes nothing and raises nothing
        (spec/05 §6, ADR-0188).
        """
        if self._status is ConstructionStatus.DISPOSED:
            return
        if self._parent is not None:
            self._parent.select_child(self)

    def can_deselect(self) -> bool:
        """True iff not disposed, parent is not None, and this VM is current."""
        return (
            self._status is not ConstructionStatus.DISPOSED
            and self._parent is not None
            and self._parent.current_child is self
        )

    def deselect(self) -> None:
        """Deselect this VM in its parent composite (a no-op once disposed).

        A refusal by the parent changes nothing and raises nothing
        (spec/05 §6, ADR-0188).
        """
        if self._status is ConstructionStatus.DISPOSED:
            return
        if self._parent is not None:
            self._parent.deselect_child(self)

    # ── Overridable lifecycle hooks (for composites/groups) ──────────────────
    def _invoke_lifecycle_hook(
        self,
        hook: Callable[[], None],
        expected_status: ConstructionStatus,
    ) -> bool:
        """Atomically admit and run a hook unless disposal already won."""
        with self._lifecycle_lock:
            if (
                self._status is not expected_status
                or self._active_hook_lease is not None
                or self._hook_admission_closed
            ):
                return False
            lease = _LifecycleHookLease()
            self._active_hook_lease = lease
            WAITS.acquire(lease, lease.owner_thread)
            # Each hook starts with a fresh deferral slot.
            self._deferred_lifecycle_future = None
        hook_failed = False
        deferred_failure: BaseException | None = None
        try:
            with _lifecycle_hook_scope(self):
                hook()
        except BaseException:
            hook_failed = True
            self._abandon_deferred_lifecycle_future(lease)
            raise
        finally:
            with self._lifecycle_lock:
                if self._active_hook_lease is lease:
                    self._active_hook_lease = None
                deferred_disposal = lease.deferred_disposal
                lease.deferred_disposal = None
            # Release before wake: a foreign dispose() that waits for this
            # lease stops counting in cycle checks before it wakes (#1182).
            WAITS.release(lease)
            lease.completed.set()
            if deferred_disposal is not None:
                # The cycle-broken dispose call has already returned, so this
                # call reports the cleanup's failure. A hook failure stays first
                # (ADR-0126, ADR-0200 §2.2).
                try:
                    deferred_disposal()
                except BaseException as error:
                    if not hook_failed:
                        deferred_failure = error
        if deferred_failure is not None:
            self._abandon_deferred_lifecycle_future(lease)
            raise deferred_failure
        return True

    def _abandon_deferred_lifecycle_future(self, lease: _LifecycleHookLease) -> None:
        """Drop the deferral of a hook call that fails.

        The next transition then starts clean. A child walk this VM created is
        cancelled: it takes no further step, but an ``after`` that has already
        started runs to its end (#745). A future the subclass supplied is only
        dropped, not cancelled, because its owner may still resolve it. The
        hook's walk is marked abandoned under the lifecycle lock first, so a
        walk already at its commit step writes no Constructed (ADR-0186,
        #1374).
        """
        with self._lifecycle_lock:
            lease.walk_abandoned = True
        abandoned = self._take_deferred_lifecycle_future()
        if abandoned is not None and abandoned in _CHILD_WALK_FUTURES:
            abandoned.cancel()

    def _on_construct(self) -> None:
        """Called between Constructing and Constructed transitions.

        Override in subclasses (e.g. composites). Base invokes the builder's
        on_construct callback.
        """
        if self._on_construct_cb is not None:
            self._on_construct_cb()

    def _on_destruct(self) -> None:
        """Called between Destructing and Destructed transitions.

        Override in subclasses. Base invokes the builder's on_destruct callback.
        """
        if self._on_destruct_cb is not None:
            self._on_destruct_cb()

    def _complete_lifecycle_hook_after(self, future: Future[None]) -> None:
        """Keep this VM transient until ``future`` settles (spec/02 §6.1).

        Supported API for subclasses. Call it from this VM's own construct or
        destruct hook (``_on_construct`` / ``_on_destruct``, including both
        phases of :meth:`reconstruct`), usually with the future that
        :meth:`_transition_children` returns::

            def _on_construct(self) -> None:
                self._complete_lifecycle_hook_after(
                    self._transition_children(
                        [self.chart, self.table], construct=True, after=self._bind
                    )
                )

        A future that already completed is settled at once: its failure is
        raised from this call, so the hook raises and this VM rolls back to
        its prior settled status. A pending future defers the terminal
        status: this VM stays ``Constructing`` / ``Destructing`` until the
        future settles, then publishes the target status on success or rolls
        back (construct to ``Destructed``, destruct to ``Constructed``) on
        failure. A hook defers at most once.

        Raises:
            RuntimeError: When this VM's own construct or destruct hook is not
                running on the calling thread, or when the hook already
                deferred its completion.
        """
        with self._lifecycle_lock:
            lease = self._active_hook_lease
            hook_running = lease is not None and lease.owner_thread == threading.get_ident()
        if not hook_running:
            raise RuntimeError(
                "_complete_lifecycle_hook_after must be called from this VM's own "
                "construct or destruct hook"
            )
        if future.done():
            future.result()
            return
        with self._lifecycle_lock:
            if self._deferred_lifecycle_future is not None:
                raise RuntimeError("a lifecycle hook already deferred completion")
            self._deferred_lifecycle_future = future

    @staticmethod
    def _transition_children(
        children: Iterable[ComponentVMProto],
        *,
        construct: bool,
        after: Callable[[], None] | None = None,
    ) -> Future[None]:
        """Construct or destruct ``children`` one at a time (spec/02 §6.1).

        Supported API for subclasses that keep child VMs in fields. Call it
        from the VM's own construct or destruct hook and hand the returned
        future to :meth:`_complete_lifecycle_hook_after`, which keeps the VM
        transient until the walk settles.

        The walk follows these rules:

        - It walks ``children`` in the given order and starts a child only
          after the previous child settled. For a reverse-order destruct, pass
          the reversed list.
        - It skips a child that is already at the target status
          (``Constructed`` for ``construct=True``, ``Destructed`` otherwise)
          and a child that is ``Disposed`` (ADR-0189). It joins a child that
          is already ``Constructing`` / ``Destructing`` and does not start it
          again.
        - A walk that lists its own VM, or that would join a child whose walk
          waits back on this VM, raises ``RuntimeError`` and starts no child
          (ADR-0255). The VM then rolls back like a failing child.
        - It waits for a background child: the future stays pending until
          the child settles, then the walk continues. A child that reaches
          ``Disposed`` meanwhile settles the wait as a success.
        - A walk that waited continues on this VM's foreground dispatcher,
          not on the thread that settled the child. A walk whose children
          all settle at once runs on the calling thread to its end
          (spec/11 §4, ADR-0218).
        - It joins a construct or destruct of a child that another thread
          starts between the walk's status read and its start call
          (ADR-0218).
        - A child that settles at any other status fails the walk with the
          child's error (or a ``RuntimeError``). The walk starts no later
          child, and it does not undo children that already reached the
          target.
        - ``after`` runs once, after every child settled at the target and
          before the VM publishes its terminal status. A raising ``after``
          fails the walk like a failing child.
        - Once a ``dispose()`` has disposed the VM whose hook drives the
          walk, the walk starts no further child and does not run ``after``.
          A child whose transition already started finishes it. The future
          then completes without error, and the VM publishes nothing more
          (spec/02 §2.4).

        Args:
            children: The child VMs, in walk order.
            construct: ``True`` to construct the children, ``False`` to
                destruct them.
            after: Optional callback that runs once after every child settled.

        Returns:
            A future that completes when the walk succeeded and fails with the
            first child (or ``after``) failure.

        Raises:
            RuntimeError: When no construct or destruct hook is running on the
                calling thread. No child is started.
        """
        return _ComponentVMBase._transition_container_children(
            children, construct=construct, after=after
        )

    @staticmethod
    def _transition_container_children(
        children: Iterable[ComponentVMProto],
        *,
        construct: bool,
        after: Callable[[], None] | None = None,
        joined: Iterable[object] = (),
        join: Callable[[object], Future[None] | None] | None = None,
        seal: Callable[[], ComponentVMProto | None] | None = None,
        is_member: Callable[[object], bool] | None = None,
    ) -> Future[None]:
        """Internal: the containers' variant of :meth:`_transition_children`.

        Not supported API (ADR-0162 §2.1). The extra parameters serve
        composites and groups only. A child in ``joined`` already started
        this transition (factory population) or is a late auto-constructed
        add: it is joined through ``join`` when that returns a future
        (default: join only), and its settled status is final, so it is never
        restarted once started. ``children`` is pulled lazily, one child at a
        time, and a ``joined`` list is read live, so a container can extend
        its walk while it runs.

        After the children and ``after`` (which runs once), a container's
        commit step ``seal`` returns a child added after the walk's last scan,
        which the walk then joins, or commits the Constructed state and returns
        ``None`` (spec/06 §5.1).

        With ``is_member``, the walk counts members only (ADR-0186). It skips
        a child that is no longer a member before it starts or joins it, and
        it ignores the result of a child that left the container while the
        walk waited on it.
        """
        if not _lifecycle_hook_is_running():
            raise RuntimeError(
                "_transition_children must be called from a construct or destruct hook"
            )
        # The VM whose hook drives this walk. Captured now, so a walk that
        # resumes on another thread still reads its owner.
        owner = _lifecycle_hook_owners()[-1]
        result: Future[None] = Future()
        # A walk that ends, by success or failure, waits on no child (ADR-0255).
        result.add_done_callback(lambda _settled: _release_walk_target(owner))
        _CHILD_WALK_FUTURES.add(result)
        iterator = iter(children)
        joined_live = joined if isinstance(joined, list) else list(joined)
        joined_ids: set[int] = set()
        joined_seen = 0

        def is_joined(child: object) -> bool:
            nonlocal joined_seen
            for entry in joined_live[joined_seen:]:
                joined_ids.add(id(entry))
            joined_seen = len(joined_live)
            return id(child) in joined_ids

        expected = ConstructionStatus.CONSTRUCTED if construct else ConstructionStatus.DESTRUCTED
        transient = ConstructionStatus.CONSTRUCTING if construct else ConstructionStatus.DESTRUCTING

        walked_all = False

        def fail(error: BaseException) -> None:
            # A walk cancelled meanwhile (#745) stays cancelled.
            if not result.done():
                result.set_exception(error)

        def stopped() -> bool:
            # A foreign dispose() published DISPOSED while the owner's hook
            # ran: the walk starts no further child, runs no ``after`` and
            # does not commit. It completes without error, and the owner's
            # commit then observes DISPOSED and publishes nothing (spec/02
            # §2.4, LIFE-015, #1163). C#, Swift and Rust stop the same way.
            if not owner._is_disposed():
                return False
            if not result.done():
                result.set_result(None)
            return True

        def advance() -> None:
            nonlocal walked_all
            while not result.done():
                if stopped():
                    return
                if not walked_all:
                    try:
                        child = next(iterator)
                    except StopIteration:
                        walked_all = True
                        # The iterator may have cancelled the walk as it
                        # ended; a cancelled walk never starts ``after``.
                        if result.done() or stopped():
                            return
                        try:
                            if after is not None:
                                after()
                        except BaseException as error:
                            fail(error)
                            return
                if walked_all:
                    # ``after`` may have cancelled the walk; then it does not
                    # commit (#745).
                    if result.done() or stopped():
                        return
                    try:
                        late = seal() if seal is not None else None
                    except BaseException as error:
                        fail(error)
                        return
                    if late is None:
                        if not result.done():
                            result.set_result(None)
                        return
                    child = late

                if stopped():
                    return
                if child.status is ConstructionStatus.DISPOSED:
                    # No lifecycle call on a Disposed child (spec/02 §6, ADR-0189).
                    continue
                try:
                    if is_member is not None and not is_member(child):
                        continue
                    if isinstance(child, _ComponentVMBase):
                        # Refuse a self-walk or a walk cycle before the walk
                        # starts or joins the child (ADR-0255).
                        _claim_walk_target(owner, child._ownership_identity)
                    child_joined = is_joined(child)
                    joining = join(child) if child_joined and join is not None else None
                    if joining is not None:
                        pending = joining
                    elif child_joined and isinstance(child, _ComponentVMBase):
                        # Check and join under the child's lifecycle lock so a
                        # child that settles meanwhile is never started again.
                        pending = child._join_transition_future(construct=construct)
                    elif child_joined and child.status not in (expected, transient):
                        raise RuntimeError(f"child '{child.name}' did not reach {expected.name}")
                    elif isinstance(child, _ComponentVMBase):
                        pending = (
                            child._construct_future() if construct else child._destruct_future()
                        )
                    else:
                        pending = Future()
                        if construct:
                            child.construct()
                        else:
                            child.destruct()
                        pending.set_result(None)
                except BaseException as error:
                    fail(error)
                    return

                def child_reached_expected(
                    completed: Future[None],
                    current: ComponentVMProto = child,
                ) -> bool:
                    # The walk no longer waits on this child (ADR-0255).
                    _release_walk_target(owner)
                    # A child that reached Disposed during the wait is skipped
                    # as a success (spec/02 §6, ADR-0189).
                    if current.status is ConstructionStatus.DISPOSED:
                        return True
                    try:
                        completed.result()
                        if current.status is not expected:
                            raise RuntimeError(
                                f"child '{current.name}' did not reach {expected.name}"
                            )
                    except BaseException as error:
                        failure: BaseException = error
                        try:
                            # A child that left the container while the walk
                            # waited on it does not fail the walk (ADR-0186).
                            if is_member is not None and not is_member(current):
                                return True
                        except BaseException as member_error:
                            failure = member_error
                        fail(failure)
                        return False
                    return True

                if pending.done():
                    # Settle inline and keep this loop as the only walker. A
                    # nested advance() here would walk the remaining children
                    # and then let this loop complete the result early.
                    if not child_reached_expected(pending):
                        return
                    continue

                def child_settled(completed: Future[None]) -> None:
                    if not child_reached_expected(completed):
                        return
                    # The walk waited, so it continues on its owner's
                    # foreground, not on the thread that settled the child
                    # (spec/02 §6, spec/11 §4, ADR-0218).
                    try:
                        owner._dispatcher.foreground.schedule(lambda _s, _st: advance())
                    except BaseException as error:
                        fail(error)

                pending.add_done_callback(child_settled)
                return

        advance()
        return result

    def _on_dispose(self) -> None:  # intentional override hook
        """Called by dispose() after status reaches Disposed. Override for cleanup."""

    def _own(self, resource: _OwnedResourceT) -> _OwnedResourceT:
        """Register a callable or ``dispose()`` resource for terminal cleanup."""
        # A forwarding decorator registers on the wrapped component (ADR-0151).
        owner = self._ownership_identity
        if owner is not self:
            return owner._own(resource)
        with self._lifecycle_lock:
            dispose_now = self._status == ConstructionStatus.DISPOSED
            if not dispose_now:
                self._owned_resources.append(resource)
        if dispose_now:
            self._dispose_owned_resource(resource)
        return resource

    def _own_member(self, member: _MemberT) -> _MemberT:
        """Register a member VM that :meth:`dispose` disposes depth-first.

        Supported API for subclasses that keep child VMs in fields
        (spec/02 §7.1)::

            self.chart = self._own_member(ChartVM(...))

        ``dispose()`` disposes the registered members in registration order,
        after a container's own children, and before the subclass
        ``_on_dispose`` hook and the resources registered with :meth:`_own`.
        With no construct or destruct hook of this VM running on another
        thread, every member reaches ``Disposed`` before this VM publishes
        ``Disposed``. For a foreign dispose, this VM publishes ``Disposed``
        first, waits for the hook or defers to its completion (ADR-0126),
        and then disposes the members (LIFE-015, ADR-0179). Every member is
        attempted; the first failure is raised after this VM's teardown
        finished (ADR-0108). A member registered after this VM reached ``Disposed``
        is disposed at once, and its failure is raised from this call.

        A member is not a container child: it gets no parent link and no
        selection, and registration does not construct it. Use
        :meth:`_transition_children` to construct and destruct it.

        Returns:
            ``member``, for inline field assignment.

        Raises:
            RuntimeError: When ``member`` is this VM (or a forwarding alias of
                it).
        """
        # A forwarding decorator registers on the wrapped component (ADR-0151).
        owner = self._ownership_identity
        if member is self or (
            isinstance(member, _ComponentVMBase) and member._ownership_identity is owner
        ):
            raise RuntimeError("a view-model cannot register itself as its own member")
        if owner is not self:
            return owner._own_member(member)
        with self._lifecycle_lock:
            dispose_now = self._status is ConstructionStatus.DISPOSED or self._members_released
            if not dispose_now:
                self._owned_members.append(member)
        if dispose_now:
            member.dispose()
        return member

    @staticmethod
    def _dispose_owned_resource(resource: Callable[[], None] | _Disposable) -> None:
        try:
            if callable(resource):
                resource()
            else:
                resource.dispose()
        except BaseException:
            # Terminal cleanup is best-effort; one failure must not block the rest.
            pass

    def _dispose_owned_resources(self) -> None:
        with self._lifecycle_lock:
            resources = self._owned_resources
            self._owned_resources = []
        for resource in reversed(resources):
            self._dispose_owned_resource(resource)

    # -- SelectNext / SelectPrevious ----------------------------------------
    # Parent enumeration (sibling navigation) is intentionally not implemented
    # in the base; subclasses with a known parent override these. The empty
    # bodies below are intentional (B027 silenced).
    def _can_select_next(self) -> bool:
        return False

    def _select_next(self) -> None:
        pass

    def _can_select_previous(self) -> bool:
        return False

    def _select_previous(self) -> None:
        pass

    # ── Internal helpers ─────────────────────────────────────────────────────
    def _refuse_during_inline_cascade_locked(self, operation: str) -> None:
        """Raise the Disposed error for a call that starts during the cascade.

        The inline cascade disposes this VM's children and members before it
        publishes Disposed. A construct, destruct or reconstruct call that
        starts in that window fails exactly as it fails on a Disposed VM,
        before the idempotent no-op and the legality and concurrency checks.
        It publishes nothing and admits no hook (spec/02 §7.2, LIFE-021).
        """
        if self._hook_admission_closed:
            raise StatusTransitionError(ConstructionStatus.DISPOSED, operation)

    def _is_disposed(self) -> bool:
        """Read the terminal-state flag under the lock.

        Lets a background completion observe a concurrently in-progress
        ``dispose()`` and abort its transition rather than resurrecting the VM
        (spec/11-threading.md §4).
        """
        with self._lifecycle_lock:
            return self._status is ConstructionStatus.DISPOSED

    def _clear_in_flight(self) -> None:
        """Clear the lifecycle in-flight guard under the lifecycle lock."""
        with self._lifecycle_lock:
            self._in_flight = False
            waiters = self._take_lifecycle_waiters_locked()
            publication, should_drain = self._enqueue_waiter_completion_locked(waiters)
        if publication is not None:
            self._await_lifecycle_publication(publication, should_drain)

    def _fail_in_flight(self, error: BaseException) -> None:
        """Clear the guard and fail every joined lifecycle waiter."""
        with self._lifecycle_lock:
            self._in_flight = False
            waiters = self._lifecycle_waiters
            self._lifecycle_waiters = []

            def fail_waiters() -> None:
                for waiter in waiters:
                    if not waiter.done():
                        waiter.set_exception(error)

            publication, should_drain = self._enqueue_lifecycle_action_locked(fail_waiters)
        self._await_lifecycle_publication(publication, should_drain)

    def _construct_future(self) -> Future[None]:
        with self._lifecycle_lock:
            # A container whose Constructed state is committed but not yet
            # published is still in flight (spec/06 §5.1).
            committing = self._construct_publication_pending
            # A walk skips a Disposed child (spec/02 §6, ADR-0189).
            if (
                self._status is ConstructionStatus.CONSTRUCTED and not committing
            ) or self._status is ConstructionStatus.DISPOSED:
                completed: Future[None] = Future()
                completed.set_result(None)
                return completed
            if self._status is ConstructionStatus.CONSTRUCTING or committing:
                waiter: Future[None] = Future()
                self._lifecycle_waiters.append(waiter)
                return waiter
        try:
            return self._start_lifecycle_future(self.construct)
        except StatusTransitionError:
            # Another thread started the construct after the read above.
            joined = self._join_raced_transition(construct=True)
            if joined is None:
                raise
            return joined

    def _construct_commit_for_running_hook(self) -> Callable[[], None]:
        """The commit step of the construct walk that the running hook starts.

        Call it from that hook, so the step is bound to the hook's lease: a
        stale walk never commits a later transition (ADR-0186, #1374).
        """
        lease = self._active_hook_lease
        return lambda: self._mark_constructed_before_publication(lease)

    def _mark_constructed_before_publication(self, lease: _LifecycleHookLease | None) -> None:
        """The container commit step: flip an in-flight construct to Constructed.

        The caller holds its membership gate, so an add reads either
        Constructing (before the flip, and its child is joined) or Constructed
        (and follows the add-after-Constructed rule). The single Constructed
        status is still published when the transition completes (spec/06 §5.1).
        """
        with self._lifecycle_lock:
            # Once disposal started, the commit is dropped (spec/02 §7.2), so
            # the state is not flipped either. A walk that its raising hook
            # abandoned commits nothing, even after a later hook was admitted
            # (ADR-0186, #1374).
            if (
                self._status is ConstructionStatus.CONSTRUCTING
                and self._in_flight
                and not self._child_transition_abandoned
                and not (lease is not None and lease.walk_abandoned)
            ):
                self._status = ConstructionStatus.CONSTRUCTED
                self._construct_publication_pending = True

    def _join_transition_future(self, *, construct: bool) -> Future[None]:
        """Join an already-started transition without ever starting a new one.

        Reads the status and registers the waiter under the lifecycle lock. A
        child that already settled at the target completes at once; any other
        settled status fails the join.
        """
        expected = ConstructionStatus.CONSTRUCTED if construct else ConstructionStatus.DESTRUCTED
        transient = ConstructionStatus.CONSTRUCTING if construct else ConstructionStatus.DESTRUCTING
        joined: Future[None] = Future()
        with self._lifecycle_lock:
            status = self._status
            # A container whose Constructed state is committed but not yet
            # published is still in flight (spec/06 §5.1).
            committing = construct and self._construct_publication_pending
            if status is transient or committing:
                self._lifecycle_waiters.append(joined)
                return joined
        if status is expected or status is ConstructionStatus.DISPOSED:
            # A walk skips a Disposed child (spec/02 §6, ADR-0189).
            joined.set_result(None)
        else:
            joined.set_exception(RuntimeError(f"child '{self.name}' did not reach {expected.name}"))
        return joined

    def _destruct_future(self) -> Future[None]:
        with self._lifecycle_lock:
            # A walk skips a Disposed child (spec/02 §6, ADR-0189).
            if self._status in (ConstructionStatus.DESTRUCTED, ConstructionStatus.DISPOSED):
                completed: Future[None] = Future()
                completed.set_result(None)
                return completed
            if self._status is ConstructionStatus.DESTRUCTING:
                waiter: Future[None] = Future()
                self._lifecycle_waiters.append(waiter)
                return waiter
        try:
            return self._start_lifecycle_future(self.destruct)
        except StatusTransitionError:
            # Another thread started the destruct after the read above.
            joined = self._join_raced_transition(construct=False)
            if joined is None:
                raise
            return joined

    def _join_raced_transition(self, *, construct: bool) -> Future[None] | None:
        """Join a transition that started between a status read and a start call.

        A walk, and an add that auto-constructs, start a child only when no
        transition of that child is in flight (spec/02 §6, ADR-0218). When
        the start call is refused because another caller started the same
        transition after the read, this returns a waiter of that
        transition. When that transition already finished at the target status, it returns a
        completed future. It returns ``None`` when no such transition is in
        flight or finished, and once the inline dispose cascade started
        (LIFE-021), so the caller re-raises the refusal.
        """
        with self._lifecycle_lock:
            if self._hook_admission_closed:
                return None
            status = self._status
            pending = self._construct_publication_pending
            if construct:
                in_flight = (
                    status is ConstructionStatus.CONSTRUCTING
                    or pending
                    # Admitted, before Constructing is published.
                    or (status is ConstructionStatus.DESTRUCTED and self._in_flight)
                )
            else:
                in_flight = status is ConstructionStatus.DESTRUCTING or (
                    # Admitted, before Destructing is published.
                    status is ConstructionStatus.CONSTRUCTED and self._in_flight and not pending
                )
            if not in_flight:
                # The raced transition already finished: the child is at the
                # walk's target, so the walk accepts it (spec/02 §6, ADR-0227 §5).
                finished = (
                    status is ConstructionStatus.CONSTRUCTED and not pending
                    if construct
                    else status is ConstructionStatus.DESTRUCTED
                )
                if not finished:
                    return None
                done: Future[None] = Future()
                done.set_result(None)
                return done
            waiter: Future[None] = Future()
            self._lifecycle_waiters.append(waiter)
            return waiter

    def _start_lifecycle_future(self, operation: Callable[[], None]) -> Future[None]:
        waiter: Future[None] = Future()
        with self._lifecycle_lock:
            self._lifecycle_waiters.append(waiter)
        try:
            operation()
        except BaseException:
            with self._lifecycle_lock:
                if waiter in self._lifecycle_waiters:
                    self._lifecycle_waiters.remove(waiter)
            raise
        with self._lifecycle_lock:
            if not self._in_flight and self._is_settled(self._status):
                if waiter in self._lifecycle_waiters:
                    self._lifecycle_waiters.remove(waiter)
                publication, should_drain = self._enqueue_waiter_completion_locked([waiter])
            else:
                publication = None
                should_drain = False
        if publication is not None:
            self._await_lifecycle_publication(publication, should_drain)
        return waiter

    @staticmethod
    def _is_settled(status: ConstructionStatus) -> bool:
        return status in (
            ConstructionStatus.CONSTRUCTED,
            ConstructionStatus.DESTRUCTED,
            ConstructionStatus.DISPOSED,
        )

    def _take_lifecycle_waiters_locked(self) -> list[Future[None]]:
        if not self._is_settled(self._status):
            return []
        waiters = self._lifecycle_waiters
        self._lifecycle_waiters = []
        return waiters

    def _take_deferred_lifecycle_future(self) -> Future[None] | None:
        with self._lifecycle_lock:
            future = self._deferred_lifecycle_future
            self._deferred_lifecycle_future = None
            return future

    def _abandon_child_transition(self) -> None:
        """Stop waiting for a pending child transition without settling this VM.

        Disposal calls this before it disposes any child (TypeScript's
        ``_abandonChildTransition``). A child walk this VM created is
        cancelled, so it drives no further child; any deferred completion
        then publishes neither its success nor its rollback status (#755).
        A container that disposes its children outside
        :meth:`_dispose_with_children` calls it first.
        """
        with self._lifecycle_lock:
            self._child_transition_abandoned = True
            pending = self._pending_deferred_future
            self._pending_deferred_future = None
        if pending is not None and pending in _CHILD_WALK_FUTURES:
            pending.cancel()

    def _await_deferred_completion(
        self, future: Future[None], settled: Callable[[Future[None]], None]
    ) -> None:
        """Run ``settled`` when ``future`` completes; disposal may cancel the walk first."""
        with self._lifecycle_lock:
            abandoned = self._child_transition_abandoned
            if not abandoned:
                self._pending_deferred_future = future
        future.add_done_callback(settled)
        # Disposal started while the hook ran: abandon the walk at once.
        if abandoned and future in _CHILD_WALK_FUTURES:
            future.cancel()

    def _take_deferred_completion(self, future: Future[None]) -> bool:
        """Release ``future``'s registration; false once disposal abandoned it."""
        with self._lifecycle_lock:
            if self._pending_deferred_future is future:
                self._pending_deferred_future = None
            return not self._child_transition_abandoned

    def _complete_deferred_lifecycle(
        self,
        future: Future[None],
        *,
        success: ConstructionStatus,
        rollback: ConstructionStatus,
    ) -> None:
        def settled(completed: Future[None]) -> None:
            def finalize(_scheduler: SchedulerBase, _state: object | None) -> None:
                try:
                    if not self._take_deferred_completion(completed):
                        return
                    try:
                        completed.result()
                    except BaseException:
                        self._set_status(rollback, unless_abandoned=True)
                    else:
                        self._set_status(success, unless_abandoned=True)
                finally:
                    self._clear_in_flight()

            self._dispatcher.foreground.schedule(finalize)

        self._await_deferred_completion(future, settled)

    def _set_status(
        self, new_status: ConstructionStatus, *, unless_abandoned: bool = False
    ) -> bool:
        """Admit a state change atomically, then publish it outside the state lock.

        Once the inline dispose cascade has started, no status other than
        Disposed commits (spec/02 §7.2, ADR-0175). With ``unless_abandoned``,
        a commit that follows a hook, or a deferred completion, publishes
        nothing once disposal has started (#755, #1167).
        """
        with self._lifecycle_lock:
            if self._status is ConstructionStatus.DISPOSED or self._hook_admission_closed:
                return False
            if unless_abandoned and self._child_transition_abandoned:
                return False

            self._status = new_status
            # The publication starts: a committed Constructed is no longer
            # pending, so subscribers observe a completed transition.
            self._construct_publication_pending = False
            publication, should_drain = self._enqueue_lifecycle_publication_locked(new_status)

        self._await_lifecycle_publication(publication, should_drain)
        return True

    def _restore_status_after_publication_failure(self, status: ConstructionStatus) -> None:
        # Gated like a rollback: once disposal started, the restore commits
        # nothing, and the VM's next status is Disposed (spec/02 §7.2).
        try:
            self._set_status(status, unless_abandoned=True)
        except BaseException:
            # The original transition publication failure remains primary.
            pass

    def _enqueue_lifecycle_publication_locked(
        self, status: ConstructionStatus
    ) -> tuple[_LifecyclePublication, bool]:
        return self._enqueue_locked(_LifecyclePublication(status))

    def _enqueue_lifecycle_action_locked(
        self, action: Callable[[], None]
    ) -> tuple[_LifecyclePublication, bool]:
        return self._enqueue_locked(_LifecyclePublication(action=action))

    def _enqueue_locked(
        self, publication: _LifecyclePublication
    ) -> tuple[_LifecyclePublication, bool]:
        """Queue *publication*; return True when the caller becomes the drainer.

        The drainer keeps draining until the queue is empty, so it owns every
        queued publication until it delivers it. The graph records that owner,
        and the drainer releases each publication before it sets ``completed``
        (spec/02 §2.4, ADR-0172).
        """
        self._lifecycle_publications.append(publication)
        drainer = self._lifecycle_drainer_thread
        should_drain = drainer is None
        if drainer is None:
            drainer = threading.get_ident()
            self._lifecycle_drainer_thread = drainer
        WAITS.acquire(publication, drainer)
        return publication, should_drain

    def _enqueue_waiter_completion_locked(
        self, waiters: list[Future[None]]
    ) -> tuple[_LifecyclePublication | None, bool]:
        if not waiters:
            return None, False

        def complete() -> None:
            for waiter in waiters:
                if not waiter.done():
                    waiter.set_result(None)

        return self._enqueue_lifecycle_action_locked(complete)

    def _drain_lifecycle_publications(self) -> None:
        """Deliver admitted transitions in order without retaining lifecycle state."""
        while True:
            with self._lifecycle_lock:
                if not self._lifecycle_publications:
                    self._lifecycle_drainer_thread = None
                    return
                publication = self._lifecycle_publications.popleft()

            try:
                if publication.action is not None:
                    publication.action()
                else:
                    status = publication.status
                    assert status is not None
                    self._hub.send(
                        ConstructionStatusChangedMessage.create(self, self._name, status)
                    )

                    # Computed/read-only properties raise only the local equivalent
                    # of INPC; setter-assigned properties alone publish hub messages.
                    self._raise_property_changed("status")
                    self._raise_property_changed("is_constructed")

                    if not self._trigger_disposed:
                        self._status_trigger.on_next(None)
            except BaseException as error:
                publication.error = error
            finally:
                # Release before wake (#1182).
                WAITS.release(publication)
                publication.completed.set()

    def _await_lifecycle_publication(
        self, publication: _LifecyclePublication, should_drain: bool
    ) -> None:
        """Drain or wait, escaping only a wait that would close a live cycle.

        A refused wait leaves the publication queued for its drainer, and the
        call returns (ADR-0117). That includes a call from the drainer itself,
        such as a status observer that disposes the VM it observes.
        """
        if should_drain:
            self._drain_lifecycle_publications()
        elif not publication.completed.is_set():
            _wait_for_lifecycle_owner(publication, publication.completed)

        if publication.completed.is_set() and publication.error is not None:
            raise publication.error

    def _finish_terminal_publication(self) -> None:
        """Complete subjects only after the queued Disposed event was delivered."""
        with self._lifecycle_lock:
            if not self._terminal_publication_pending or self._trigger_disposed:
                return
            self._terminal_publication_pending = False
            self._trigger_disposed = True
            active_property_notifications = self._active_property_notifications
            if active_property_notifications:
                self._property_notification_teardown_pending = True

        try:
            self._status_trigger.on_completed()
        except BaseException:
            pass
        try:
            self._status_trigger.dispose()
        except BaseException:
            pass
        # Completed, never disposed (ADR-0242): a racing emission is then a
        # silent no-op, not a DisposedException from a disposed subject.
        try:
            self._selection_trigger.on_completed()
        except BaseException:
            pass
        if active_property_notifications == 0:
            try:
                self._property_changed_subject.on_completed()
            except BaseException:
                pass
            try:
                self._property_changed_subject.dispose()
            except BaseException:
                pass


# The private name stays for existing imports inside and outside the package.
_ComponentVMBase = ComponentVMBase
