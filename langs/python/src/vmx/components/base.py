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

import builtins
import dataclasses
import logging
import threading
import weakref
from abc import ABC, abstractmethod
from collections import deque
from collections.abc import Awaitable, Callable, Iterable, Iterator, Mapping, Sequence
from concurrent.futures import Future
from contextlib import AbstractContextManager, contextmanager
from functools import partial
from typing import TYPE_CHECKING, Any, Protocol, TypeVar, overload

import reactivex as rx
from reactivex.abc import SchedulerBase
from reactivex.subject import Subject

from vmx._disposal_scope import _DisposalScope
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import commands as _commands
from vmx._reactive import diagnostics as _diagnostics
from vmx._reactive import native as _native
from vmx._reactive import reactions as _reactions
from vmx._reactive import registration as _registration
from vmx._reactive.activation import activate_identity
from vmx._reactive.command_tracking import mark_library_command
from vmx._reactive.graph import LibraryOperation, in_frame
from vmx._reactive.registration import Memo, Signal, StateWriter, VMState
from vmx._subscriber_failures import log_stream_fed_failure
from vmx._wait_for_graph import WAITS
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.commands.relay_command import RelayCommand, RelayCommandOf
from vmx.components import _members
from vmx.components._members import _MEMBER_OWNER_LOCK
from vmx.components._ownership import _ParentCompositeVM, would_close_owner_cycle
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
    from vmx.state.async_resource_vm import AsyncResourceRetention, AsyncResourceVM


_logger = logging.getLogger(__name__)


@dataclasses.dataclass(frozen=True)
class _Transition:
    """The statuses of one lifecycle direction (spec/02 §2.4, §2.5)."""

    operation: str
    transient: ConstructionStatus
    settled: ConstructionStatus
    rollback: ConstructionStatus


_CONSTRUCT = _Transition(
    "construct",
    ConstructionStatus.CONSTRUCTING,
    ConstructionStatus.CONSTRUCTED,
    ConstructionStatus.DESTRUCTED,
)
_DESTRUCT = _Transition(
    "destruct",
    ConstructionStatus.DESTRUCTING,
    ConstructionStatus.DESTRUCTED,
    ConstructionStatus.CONSTRUCTED,
)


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

# ``_member`` returns the member's own type (proposal §4.4).
_ReactiveMemberT = TypeVar("_ReactiveMemberT", bound="ComponentVMBase")

# The value type of a registered signal or memo (proposal §4.4).
_ValueT = TypeVar("_ValueT")
_KeyT = TypeVar("_KeyT")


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


def _transition_container_children(
    children: Iterable[ComponentVMProto], *, construct: bool
) -> Future[None]:
    from vmx.components._child_walk import transition_container_children

    return transition_container_children(children, construct=construct)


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


# ── The send paths of the helpers (registered reactive state, phase 3a) ──────
# The bodies of the helper pair and the local-only raise. While native tracking
# is off, the methods call them directly; while it is on, vmx._reactive.native
# wraps them as publications: a commit, a producer flush, then the delivery
# that holds the drain (R9.8, R15.2). They are module functions, so that a
# forwarding decorator gains no base member.


def _deliver_notification(vm: ComponentVMBase, property_name: str) -> None:
    """The helper pair: one hub message, then one VM-local property notification."""
    with vm._lifecycle_lock:
        if vm._status == ConstructionStatus.DISPOSED or vm._trigger_disposed:
            return
        vm._active_property_notifications += 1
    first_error: BaseException | None = None
    try:
        vm._hub.send(PropertyChangedMessage.create(vm, vm._name, property_name))
    except BaseException as error:
        if first_error is None:
            first_error = error
    # This call was admitted before disposal. Its local half must still run
    # if a hub observer disposes the VM re-entrantly.
    try:
        vm._property_changed_subject.on_next(property_name)
    except BaseException as error:
        if first_error is None:
            first_error = error
    with vm._lifecycle_lock:
        vm._active_property_notifications -= 1
        if vm._active_property_notifications == 0 and vm._property_notification_teardown_pending:
            vm._property_notification_teardown_pending = False
            for step in (
                vm._property_changed_subject.on_completed,
                vm._property_changed_subject.dispose,
            ):
                try:
                    step()
                except BaseException as error:
                    if first_error is None:
                        first_error = error
    if first_error is not None:
        raise first_error


def _emit_local(vm: ComponentVMBase, property_name: str) -> None:
    """The local-only raise: *property_name* on the VM-local subject, until the teardown."""
    if not vm._trigger_disposed:
        vm._property_changed_subject.on_next(property_name)


def _notify_committed(vm: ComponentVMBase, property_name: str) -> None:
    """The helper for a native node that the library committed where it stored the value.

    It calls the overridable helper; while native tracking is on, the
    publication commits nothing more (R15.2).
    """
    if _native.active:
        _native.send_committed(vm, property_name, vm._notify_property_changed)
    else:
        vm._notify_property_changed(property_name)


def _raise_committed(vm: ComponentVMBase, property_name: str) -> None:
    """The local-only raise of a status transition, which committed its nodes (R15.2)."""
    if _native.active:
        _native.send_committed(vm, property_name, vm._raise_property_changed)
    else:
        vm._raise_property_changed(property_name)


def _deliver_status(vm: ComponentVMBase, status: ConstructionStatus) -> None:
    """One status publication: the hub message, the two local raises, then the trigger."""
    vm._hub.send(ConstructionStatusChangedMessage.create(vm, vm._name, status))

    # Computed/read-only properties raise only the local equivalent
    # of INPC; setter-assigned properties alone publish hub messages.
    _raise_committed(vm, "status")
    _raise_committed(vm, "is_constructed")

    if not vm._trigger_disposed:
        vm._status_trigger.on_next(None)


def _select(vm: ComponentVMBase) -> None:
    if vm._status is ConstructionStatus.DISPOSED:
        return
    if vm._parent is not None:
        vm._parent.select_child(vm)


def _deselect(vm: ComponentVMBase) -> None:
    if vm._status is ConstructionStatus.DISPOSED:
        return
    if vm._parent is not None:
        vm._parent.deselect_child(vm)


def _flush_before_disposed(vm: ComponentVMBase, resume: bool) -> bool:
    """R9.5: deliver *vm*'s queued announcements before it publishes Disposed.

    Hook admission closes first, as for an inline dispose cascade, so an
    observer that the flush runs starts no lifecycle transition (spec/02
    §7.2). Return False when this dispose() call is a no-op, as the checks of
    the terminal section decide.
    """
    with vm._lifecycle_lock:
        if vm._status is ConstructionStatus.DISPOSED or (vm._member_disposal_active and not resume):
            return False
        vm._hook_admission_closed = True
    _native.flush(vm)
    return True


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
    # joining (ADR-0255). Read and written under the walk-target lock in
    # vmx.components._child_walk only.
    _walk_target: _ComponentVMBase | None = None

    # Members (vmx.components._members). True while this VM is a member that
    # follows the lifecycle of ``_member_owner`` (proposal R11.1).
    _lifecycle_member: bool = False
    # True once the member walk of the current construct is over (R11.4). Set
    # and read under the lifecycle lock; a construct clears it.
    _member_walk_done: bool = False
    # Set while a destruct waits for its member walk before ``_on_destruct``.
    _on_destruct_pending: bool = False

    # Registered reactive state (vmx._reactive, proposal R3 and R4). Class
    # defaults, because a forwarding decorator skips this initializer
    # (ADR-0221); a VM that registers nothing allocates nothing.
    # The record of the registered names, made at the first registration.
    _reactive_state: VMState | None = None
    # Set once by the first activation (R4), never cleared.
    _reactive_activated: bool = False
    # Set once by the first dispose() call (R13.3 step 1), also when a
    # container defers the rest: registrations are released from then on
    # (R3.4), and activation is refused (R4.3).
    _reactive_disposal_started: bool = False
    # The reaction scope is open from step 5 of a construct (R13.1) until the
    # destruct pauses the constructed-kind reactions (R13.2 step 2): one that is
    # registered then starts at once (R12.2). While they are paused, a change
    # runs none of them.
    _reaction_scope_open: bool = False
    _reactions_paused: bool = False
    # Set while a dispose() tears the reactions down (R13.3 step 2). Any further
    # dispose() then returns at once, as during the member cascade.
    _reaction_teardown_active: bool = False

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
        # The VM that registered this one with ``_own_member``, until that VM
        # takes its members for disposal (spec/02 §7.1, ADR-0403).
        self._member_owner: _ComponentVMBase | None = None
        # Set from dispose() entry until the member cascade and the terminal
        # publication finished. Any further dispose(), re-entrant or from
        # another thread, returns at once; the first call finishes the work.
        self._member_disposal_active: bool = False

        # ── Lifecycle state ──────────────────────────────────────────────────
        self._status: ConstructionStatus = ConstructionStatus.DESTRUCTED
        self._in_flight: bool = False
        # Present while the in-flight transition publishes its settled status,
        # and signalled when that transition ends. Another thread's lifecycle
        # call waits for the signal (see _admit_transition).
        self._settlement: threading.Event | None = None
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
    # status, is_constructed and is_current are native nodes of registered
    # reactive state (R15.1): a read inside a frame is tracked.
    @property
    def status(self) -> ConstructionStatus:
        """Current lifecycle state."""
        if _native.active:
            _native.track(self, "status")
        return self._status

    @property
    def is_constructed(self) -> bool:
        """True when Status == Constructed (invariant per spec/02-lifecycle.md)."""
        if _native.active:
            _native.track(self, "is_constructed")
        return self._status == ConstructionStatus.CONSTRUCTED

    # ── IsCurrent / Parent ───────────────────────────────────────────────────
    @property
    def is_current(self) -> bool:
        """True when this VM is the current selection of its parent."""
        if _native.active:
            _native.track(self, "is_current")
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
        """Publish a current-flag commit after container coordination is released.

        The selection move committed the native node (R15.2).
        """
        try:
            _notify_committed(self, "is_current")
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
        ``completes_after_dispose`` so external subscribers cannot ``on_next``/``dispose``
        the internal stream and corrupt other subscribers.
        """
        surface = completes_after_dispose(self._property_changed_subject)

        def subscribe(_scheduler: SchedulerBase) -> rx.Observable[str]:
            # Trigger (b): a subscription activates this VM first (proposal R4.2).
            activate_identity(self)
            return surface

        return rx.defer(subscribe)

    def _raise_property_changed(self, property_name: str) -> None:
        """Emit *property_name* only on the VM-local property_changed subject.

        While native tracking is on, it is a publication: it commits the native
        node *property_name*, and this VM's queued announcements go first (R9.8,
        R15.2, R16.7). It bumps the announcement node of *property_name* first
        (R15.3).
        """
        if self._reactive_state is not None:
            _diagnostics.note_send(self, property_name, "_raise_property_changed")
        if _native.sends_tracked:
            _native.raise_local(self, property_name, partial(_emit_local, self, property_name))
            return
        _emit_local(self, property_name)

    def _notify_property_changed(self, property_name: str) -> None:
        """Publish one hub message, then one VM-local property notification.

        While native tracking is on, a call that the graph did not make is a
        publication: it commits the native node *property_name*, this VM's
        queued announcements go first, and the pair holds the drain (R9.8,
        R15.2). Inside an evaluation frame it still delivers, commits nothing
        and is reported (R16.7). Every call, the graph's own included, bumps the
        announcement node of *property_name* first (R15.3). Development reports a
        hand-written call for a registered name (R19.3).
        """
        if self._reactive_state is not None:
            _diagnostics.note_send(self, property_name, "_notify_property_changed")
        if _native.sends_tracked:
            _native.notify(self, property_name, _deliver_notification)
            return
        _deliver_notification(self, property_name)

    # ── Registered reactive state (vmx._reactive; proposal §4.4, internal) ────
    # Each helper raises ReactiveWriteError inside an evaluation frame before it
    # changes anything (R16.7). After disposal started, a registration installs
    # nothing (R3.4). A forwarding decorator registers its own names; its
    # activation and disposal follow its identity, and its announcements go
    # through the wrapped VM (R3.8, ADR-0221).

    def _observable(
        self, equals: Mapping[str, Callable[[Any, Any], bool]] | None = None, /, **initial: Any
    ) -> StateWriter:
        """Register public state, one node per keyword in keyword order (R3.1).

        Each name gets a class data descriptor: reading it is a tracked read,
        and assigning it raises ``AttributeError``. Write through the returned
        writer: ``writer(**patch)`` is one write. Registration announces
        nothing; on an activated VM it evaluates the registered computeds again
        (R3.13). ``equals`` maps a name to its equality; the default is ``==``.
        """
        return _registration.observable(self, equals, initial)

    def _signal(
        self, initial: _ValueT, equals: Callable[[_ValueT, _ValueT], bool] | None = None
    ) -> Signal[_ValueT]:
        """A private signal (R3.11): ``value`` is a tracked read, an assignment one write."""
        return _registration.signal(self, initial, equals)

    def _computed(self, *names: str, **equals: Callable[[Any, Any], bool]) -> None:
        """Register ``property`` getters as computed properties (R3.2).

        The positional names, then the keyword names, which pass an equality
        (R3.5). Before activation a read calls the getter (R3.10); after it, a
        read is memoized and each change is announced (R3.9, R4).
        """
        _registration.computed(self, names, equals)

    def _memo(
        self,
        fn: Callable[[_ValueT | None], _ValueT],
        equals: Callable[[_ValueT, _ValueT], bool] | None = None,
    ) -> Memo[_ValueT]:
        """A private memo (R3.11): lazy and memoized; ``fn`` receives the previous value."""
        return _registration.memo(self, fn, equals)

    def _invalidate(self, *names: str) -> None:
        """One write that evaluates the registered computeds *names* again (R6.1)."""
        _registration.invalidate(self, names)

    def _change(self) -> AbstractContextManager[None]:
        """One change (R7): ``with self._change(): ...``, which must not contain ``await``."""
        return _registration.change_scope()

    def _relay_command(
        self,
        task: Callable[[], None],
        can_execute: Callable[[], bool] | None = None,
        *,
        triggers: Sequence[rx.Observable[object]] = (),
    ) -> RelayCommand:
        """Build a ``RelayCommand`` and own it in one call (R10.1).

        ``dispose()`` of this VM disposes it with the other :meth:`_own`
        resources. ``triggers`` are for inputs outside registered state (R10.6).
        """
        return _commands.relay_command(self, task, can_execute, triggers)

    def _relay_command_of(
        self,
        task: Callable[[_ValueT], None],
        can_execute: Callable[[_ValueT], bool] | None = None,
        *,
        triggers: Sequence[rx.Observable[object]] = (),
    ) -> RelayCommandOf[_ValueT]:
        """Build a ``RelayCommandOf`` and own it, as :meth:`_relay_command` does."""
        return _commands.relay_command_of(self, task, can_execute, triggers)

    def _async_relay_command(
        self,
        task: Callable[[], Awaitable[None]],
        can_execute: Callable[[], bool] | None = None,
        *,
        triggers: Sequence[rx.Observable[object]] = (),
        throw_on_cancel: bool = False,
    ) -> AsyncRelayCommand:
        """Build an ``AsyncRelayCommand`` and own it, as :meth:`_relay_command` does."""
        return _commands.async_relay_command(self, task, can_execute, triggers, throw_on_cancel)

    def _reactive_children(self) -> Iterable[_ComponentVMBase]:
        """The materialized container children, in container order (R4.1 step 2)."""
        return ()

    def _effect(self, fn: Callable[[], Callable[[], None] | None]) -> Callable[[], None]:
        """Run ``fn`` while this VM is constructed, and again when a value it read changes (R12.3).

        ``fn`` may write, and it may return a cleanup, which runs before the
        next run and at the stop. The returned handle removes the effect
        (R12.10). An effect that is registered in ``_on_construct`` belongs to
        that construct.
        """
        return _reactions.effect(self, fn)

    def _reaction(
        self,
        select: Callable[[], _ValueT],
        handler: Callable[[_ValueT, _ValueT], None],
        *,
        equals: Callable[[_ValueT, _ValueT], bool] | None = None,
        immediate: bool = False,
        alive: bool = False,
    ) -> Callable[[], None]:
        """Call ``handler(value, previous)`` when the value of ``select`` changes (R12.4).

        With ``immediate``, each start also calls it. An ``alive`` reaction runs
        from the activation until the disposal starts, in every status (R12.5).
        Otherwise as :meth:`_effect`.
        """
        return _reactions.reaction(self, select, handler, equals, immediate, alive)

    def _while_constructed(
        self, setup: Callable[[], Callable[[], None] | _Disposable | None]
    ) -> Callable[[], None]:
        """Run ``setup`` at each start and release the resource it returns at the stop (R12.6)."""
        return _reactions.while_constructed(self, setup)

    def _keyed_resource(
        self,
        *,
        key: Callable[[], _KeyT],
        load: Callable[[_KeyT], Awaitable[_ValueT]],
        enabled: Callable[[], bool] | None = None,
        auto_load: bool = False,
        cancel_when_disabled: bool = True,
        retry_on_enable: bool = True,
        resume_cancelled_first_load: bool = True,
        equals: Callable[[_KeyT, _KeyT], bool] | None = None,
        name: str | None = None,
        retention: AsyncResourceRetention | None = None,
        cleanup_value: Callable[[_ValueT], None] | None = None,
    ) -> AsyncResourceVM[_ValueT]:
        """An ``AsyncResourceVM`` member that loads the value of ``key()`` (R14.1).

        A driver follows ``key()`` and ``enabled()`` while this VM is
        constructed: with ``auto_load`` it makes the first load, a key change
        loads again, a disable cancels a load in flight, and the next enable
        makes that load again (R14.4, R14.6). The resource is named ``name`` or
        ``<name of this VM>:resource``. ``retention`` ``None`` is
        ``DISCARD_PREVIOUS``.
        """
        from vmx._reactive import keyed

        return keyed.keyed_resource(
            self,
            load,
            keyed.DriverOptions(
                key,
                enabled,
                auto_load,
                cancel_when_disabled,
                retry_on_enable,
                resume_cancelled_first_load,
                equals,
            ),
            name,
            retention,
            cleanup_value,
        )

    def _follow_key(
        self,
        resource: AsyncResourceVM[Any],
        *,
        key: Callable[[], _KeyT],
        enabled: Callable[[], bool] | None = None,
        auto_load: bool = False,
        cancel_when_disabled: bool = True,
        retry_on_enable: bool = True,
        resume_cancelled_first_load: bool = True,
        equals: Callable[[_KeyT, _KeyT], bool] | None = None,
    ) -> Callable[[], None]:
        """Install the driver of :meth:`_keyed_resource` for a resource that exists (R14.2).

        Its loader reads its own inputs. The returned handle removes the driver
        (R12.10). Raises ``TypeError`` when *resource* is no ``AsyncResourceVM``.
        """
        from vmx._reactive import keyed

        return keyed.follow_key(
            self,
            resource,
            keyed.DriverOptions(
                key,
                enabled,
                auto_load,
                cancel_when_disabled,
                retry_on_enable,
                resume_cancelled_first_load,
                equals,
            ),
        )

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
        return mark_library_command(builder.build())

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

    # ── Lifecycle: construct and destruct ────────────────────────────────────
    # While native tracking is on, a lifecycle call inside a frame raises
    # ReactiveWriteError inside an evaluation frame, before it changes
    # anything, and otherwise runs untracked (R5.7, R16.7). Each status
    # transition is its own publication (R15.2).
    def construct(self) -> None:
        """Transitions Destructed → Constructing → Constructed.

        Idempotent from Constructed (no-op, no message emitted).
        """
        if _native.active and in_frame():
            _native.call("construct()", lambda: self._run_transition(_CONSTRUCT))
            return
        self._run_transition(_CONSTRUCT)

    def destruct(self) -> None:
        """Transitions Constructed → Destructing → Destructed.

        Idempotent from Destructed (no-op, no message emitted).
        """
        if _native.active and in_frame():
            _native.call("destruct()", lambda: self._run_transition(_DESTRUCT))
            return
        self._run_transition(_DESTRUCT)

    def _run_transition(self, transition: _Transition) -> None:
        """The one body of construct and destruct, run for one direction value."""
        if not self._admit_transition(transition.operation, transition.settled):
            if transition is _CONSTRUCT:
                # A construct of a Constructed VM activates the forwarding
                # decorators that registered on it since (R3.8, R4.3).
                activate_identity(self)
            return
        if not self._publish_transient(transition):
            return
        hook = self._construct_hook if transition is _CONSTRUCT else self._destruct_hook
        if self._background:
            self._schedule_background_transition(transition, hook)
        else:
            self._run_transition_inline(transition, hook)

    def _admit_transition(self, operation: str, idempotent: ConstructionStatus | None) -> bool:
        """Admit a lifecycle transition, after a transition that only publishes has ended.

        A transition keeps the in-flight guard while it publishes its settled
        status. Another thread's call waits until that transition ends, and
        the state it then finds decides it (spec/02 §2.4). The thread that
        delivers the publication never waits, nor does a call whose wait would
        close a wait-for cycle. The guard refuses those at once.
        """
        may_wait = True
        while True:
            with self._lifecycle_lock:
                settlement = self._settlement
                if (
                    not may_wait
                    or settlement is None
                    or self._lifecycle_drainer_thread == threading.get_ident()
                    or self._hook_admission_closed
                    or self._status is ConstructionStatus.DISPOSED
                ):
                    return self._admit_transition_locked(operation, idempotent)
            may_wait = _wait_for_lifecycle_owner(settlement, settlement)

    def _admit_transition_locked(
        self, operation: str, idempotent: ConstructionStatus | None
    ) -> bool:
        """Admit a lifecycle transition. Caller holds the lifecycle lock.

        Returns ``False`` for an idempotent no-op, when the VM already has the
        status the transition settles at. Construct and destruct pass that status;
        reconstruct passes ``None``.
        """
        self._refuse_during_inline_cascade_locked(operation)
        if idempotent is not None and self._status == idempotent:
            # A committed Constructed whose publication is pending is still in flight.
            if idempotent is ConstructionStatus.CONSTRUCTED and self._construct_publication_pending:
                raise StatusTransitionError(self._status, operation)
            return False

        # Validate transition (raises StatusTransitionError for illegal states).
        require(self._status, operation)

        # Concurrency guard.
        if self._in_flight:
            raise StatusTransitionError(self._status, operation)
        self._in_flight = True
        return True

    def _publish_transient(self, transition: _Transition) -> bool:
        """Publish the transient status. Returns ``False`` when disposal won.

        A construct then activates this VM, after Constructing is published
        and before ``_on_construct`` runs inline or in the background (trigger
        (a) of registered reactive state, R4.2, R13.1). A failing baseline is
        an error node, so only an interrupt fails it; it rolls back as a
        failing publication does.
        """
        try:
            admitted = self._set_status(transition.transient)
            if admitted and transition is _CONSTRUCT:
                activate_identity(self)
        except BaseException as error:
            self._restore_status_after_publication_failure(transition.rollback)
            self._fail_in_flight(error)
            raise
        if not admitted:
            self._clear_in_flight()
            return False
        if transition is _DESTRUCT:
            # R13.2 step 3: while every member is still Constructed.
            self._stop_reactions()
        return True

    def _schedule_background_transition(
        self, transition: _Transition, hook: Callable[[], None]
    ) -> None:
        # The transient status was already published synchronously (by the caller),
        # so subscribers see the transition start, then the hook runs on background.
        def _bg(scheduler: SchedulerBase, state: object | None) -> None:
            # dispose() may have run between scheduling and execution.
            # Re-check the terminal state under the lock and abort if disposed
            # (spec/02 invariant 3): no hook, no marshalled emission.
            if self._is_disposed():
                self._clear_in_flight()
                return

            try:
                if not self._invoke_lifecycle_hook(hook, transition.transient):
                    self._clear_in_flight()
                    return
            except BaseException:
                # VMX-007: a throwing background hook must not wedge the VM in the
                # transient status. Roll _status back to the prior settled state
                # — marshalled onto the foreground per VMX-025 and re-checking
                # Disposed under the lock inside _set_status — and clear the
                # in-flight guard so the VM is recoverable, then re-raise. Under the
                # immediate dispatcher the rollback runs inline and the exception
                # surfaces to the caller; on a real background scheduler it is
                # unobserved on the pool thread (delivering it to an awaiter is
                # tracked by VMX-049).
                def _fg_rollback(_scheduler: SchedulerBase, _state: object | None) -> None:
                    try:
                        self._set_status(transition.rollback, unless_abandoned=True)
                    finally:
                        self._clear_in_flight()

                self._dispatcher.foreground.schedule(_fg_rollback)
                raise

            deferred = self._take_deferred_lifecycle_future()
            if deferred is not None:
                self._complete_deferred_lifecycle(deferred, transition)
                return

            # VMX-025: marshal the terminal emission onto the foreground scheduler so
            # subscribers observe the status change on the foreground (UI) thread, not
            # the background (pool) thread. _set_status re-checks DISPOSED under the
            # lock, so a dispose() landing before this marshalled emission runs still
            # aborts the transition — no resurrection, no post-dispose publish, no
            # on_next on a disposed Subject (VMX-004).
            def _fg_settle(_scheduler: SchedulerBase, _state: object | None) -> None:
                try:
                    self._commit_settled(transition)
                finally:
                    self._clear_in_flight()

            self._dispatcher.foreground.schedule(_fg_settle)

        self._dispatcher.background.schedule(_bg)

    def _run_transition_inline(self, transition: _Transition, hook: Callable[[], None]) -> None:
        completion_deferred = False
        try:
            if self._is_disposed():
                return
            try:
                if not self._invoke_lifecycle_hook(hook, transition.transient):
                    return
            except BaseException:
                # VMX-007: roll _status back to the prior settled state under the same
                # lock _set_status uses, then re-raise so the caller sees the original
                # failure. The VM is left recoverable instead of wedged in the transient.
                self._set_status(transition.rollback, unless_abandoned=True)
                raise
            deferred = self._take_deferred_lifecycle_future()
            if deferred is not None:
                completion_deferred = True
                self._complete_deferred_lifecycle(deferred, transition)
                return
            # A dispose() whose inline cascade started after the hook returned drops
            # this commit (spec/02 §7.2, #1167).
            self._commit_settled(transition)
        finally:
            if not completion_deferred:
                self._clear_in_flight()

    # ── Lifecycle: reconstruct ───────────────────────────────────────────────
    def reconstruct(self) -> None:
        """Destructs then re-constructs this VM atomically.

        Emits four messages: Destructing, Destructed, Constructing, Constructed.
        """
        if _native.active and in_frame():
            _native.call("reconstruct()", lambda: ComponentVMBase.reconstruct(self))
            return
        self._admit_transition("reconstruct", None)

        # Destruct phase. Publication must happen after releasing the state
        # lock so opposing lifecycle observers cannot retain two VM locks.
        if not self._publish_transient(_DESTRUCT):
            return

        completion_deferred = False
        try:
            if self._is_disposed():
                return
            completion_deferred = self._run_reconstruct_destruct(self._destruct_hook)
        finally:
            if not completion_deferred:
                self._clear_in_flight()

    def _run_reconstruct_destruct(self, hook: Callable[[], None]) -> bool:
        """Run a destruct hook of a reconstruct, then the construct phase.

        Return True when a deferral completes the rest and clears the guard.
        """
        try:
            if not self._invoke_lifecycle_hook(hook, ConstructionStatus.DESTRUCTING):
                return False
        except BaseException:
            # VMX-007: a failed destruct phase rolls back to Constructed
            # (the state reconstruct started from) so the VM stays recoverable.
            self._set_status(ConstructionStatus.CONSTRUCTED, unless_abandoned=True)
            raise
        deferred = self._take_deferred_lifecycle_future()
        if deferred is not None:
            self._continue_reconstruct_after_deferred_destruct(deferred)
            return True
        return self._continue_reconstruct_with_construct_phase()

    def _continue_reconstruct_with_construct_phase(self) -> bool:
        # Once disposal started, the destruct phase commits nothing and the
        # construct phase does not start (spec/02 §7.2, ADR-0175).
        if not self._set_status(
            ConstructionStatus.DESTRUCTED, unless_abandoned=True, settles=False
        ):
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
            # Trigger (a) of the construct phase (R4.2); activation is idempotent (R4.3).
            activate_identity(self)
            if not self._invoke_lifecycle_hook(
                self._construct_hook, ConstructionStatus.CONSTRUCTING
            ):
                return False
        except BaseException:
            self._set_status(ConstructionStatus.DESTRUCTED, unless_abandoned=True)
            raise

        deferred_construct = self._take_deferred_lifecycle_future()
        if deferred_construct is not None:
            self._complete_deferred_lifecycle(deferred_construct, _CONSTRUCT)
            return True

        self._commit_settled(_CONSTRUCT)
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
                    try:
                        self._set_status(ConstructionStatus.CONSTRUCTED, unless_abandoned=True)
                    finally:
                        self._clear_in_flight()
                    return

                stage = self._take_next_stage(_DESTRUCT)
                try:
                    if stage is None:
                        deferred = self._continue_reconstruct_with_construct_phase()
                    else:
                        deferred = self._run_reconstruct_destruct(stage)
                    if not deferred:
                        self._clear_in_flight()
                except BaseException:
                    if stage is not None:
                        self._log_late_failure(_DESTRUCT)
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
        if _native.active and in_frame():
            _native.call("dispose()", lambda: ComponentVMBase.dispose(self))
            return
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
        self._reactive_disposal_started = True
        # A pending child walk is abandoned before any child is disposed, so a
        # child reaching Disposed does not roll this VM back first (#755).
        self._abandon_child_transition()
        if not resume and not self._begin_disposal():
            return
        native = _native.active
        first_error: BaseException | None = None
        # The publication of Disposed is one status transition (R15.2).
        transition: LibraryOperation | None = None

        def attempt(action: Callable[[], None]) -> None:
            nonlocal first_error
            try:
                action()
            except BaseException as error:
                if first_error is None:
                    first_error = error

        # The drain is taken before the lock: its holder can need the lock (R13.4, R18.3). The
        # transition keeps it until Disposed is published.
        held = _native.enter_drain() if native else None
        try:
            # R9.5: while native tracking is on, this VM's queued announcements go
            # before its Disposed; the drain drops what it queues after Disposed.
            if native and _native.has_queued(self) and not _flush_before_disposed(self, resume):
                return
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
                    if native:
                        transition = _native.begin_status(self, ConstructionStatus.DISPOSED)
                    self._status = ConstructionStatus.DISPOSED
                    self._construct_publication_pending = False
                    publication, should_drain = self._enqueue_lifecycle_publication_locked(
                        ConstructionStatus.DISPOSED
                    )
                    self._terminal_publication_pending = True
                    waiters = self._take_lifecycle_waiters_locked()
                    _waiter, waiter_should_drain = self._enqueue_waiter_completion_locked(waiters)
                    should_drain |= waiter_should_drain
        finally:
            if held is not None:
                _native.leave_drain(held)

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
        if transition is not None:
            attempt(partial(_native.end_status, transition))
        # After Disposed is published, in both disposal orders, a composite
        # parent clears this VM as current before dispose() returns (spec/06
        # §4.3 rule 9, ADR-0189). The parent skips the clear during its own
        # dispose cascade.
        parent = self._parent
        if parent is not None:
            attempt(lambda: parent._child_disposed(self))
        # A member that reaches Disposed leaves its owner (R11.5).
        _members.member_disposed(self)

        def finish_disposal() -> None:
            nonlocal first_error
            # A container reaches its child cascade only after the admitted
            # foreign hook released its lease (LIFE-013 within LIFE-015).
            if cascade is not None:
                cascade_error = cascade()
                if first_error is None:
                    first_error = cascade_error
            attempt(self._on_dispose)
            # R13.3 step 7, before the owned resources, the helper commands among them.
            attempt(partial(_reactions.release_graph, self))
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

    def _begin_disposal(self) -> bool:
        """R13.3 steps 1 and 2: start the disposal and tear the reactions down.

        From the ``dispose()`` call on, registrations are released, activation
        is refused and no reaction runs (R3.4, R4.3, R12.2). The teardowns run
        while the children and members are still alive, also when a container
        defers the rest. Return False when this VM is disposed, or another
        ``dispose()`` call finishes the work.
        """
        self._reactive_disposal_started = True
        with self._lifecycle_lock:
            if (
                self._status is ConstructionStatus.DISPOSED
                or self._member_disposal_active
                or self._reaction_teardown_active
            ):
                return False
            if not _reactions.has_started(self):
                return True
            # A teardown starts no lifecycle transition, as in the cascade (spec/02 §7.2), and a
            # hook that ends on another thread meanwhile publishes no status: Disposed is the
            # next one (R13.4).
            self._hook_admission_closed = True
            self._reaction_teardown_active = True
        try:
            _reactions.tear_down(self)
        finally:
            with self._lifecycle_lock:
                self._reaction_teardown_active = False
        return True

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
            for member in members:
                if isinstance(member, _ComponentVMBase):
                    identity = member._ownership_identity
                    if identity._member_owner is self:
                        _members.release_member(identity)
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
        # R5.7, R15.2: a library mutation while native tracking is on.
        if _native.active:
            _native.run("select()", partial(_select, self))
            return
        _select(self)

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
        if _native.active:
            _native.run("deselect()", partial(_deselect, self))
            return
        _deselect(self)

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
        from vmx.components._child_walk import transition_container_children

        return transition_container_children(children, construct=construct, after=after)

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
        :meth:`_transition_children` to construct and destruct it. The member
        records this VM as its owner until this VM takes its members for
        disposal; registering it again from this VM keeps one registration.

        Returns:
            ``member``, for inline field assignment.

        Raises:
            RuntimeError: When ``member`` is this VM (or a forwarding alias of
                it), or an owner above this VM, reached through container and
                hierarchy parents and member owners (ADR-0403).
            ValueError: When ``member`` has a composite, group or aggregate
                parent, or another VM registered it. Nothing is registered.
        """
        # A forwarding decorator registers on the wrapped component (ADR-0151).
        owner = self._ownership_identity
        if member is self or (
            isinstance(member, _ComponentVMBase) and member._ownership_identity is owner
        ):
            raise RuntimeError("a view-model cannot register itself as its own member")
        if owner is not self:
            return owner._own_member(member)
        identity: _ComponentVMBase | None = None
        if isinstance(member, _ComponentVMBase):
            identity = member._ownership_identity
            if would_close_owner_cycle(self, identity):
                raise RuntimeError("member registration would create an ownership cycle")
        owned = False
        with self._lifecycle_lock, _MEMBER_OWNER_LOCK:
            if identity is not None:
                registered_by = identity._member_owner
                if registered_by is self:
                    return member
                owned = registered_by is not None or identity._ownership_parent is not None
            dispose_now = self._status is ConstructionStatus.DISPOSED or self._members_released
            if not owned and not dispose_now:
                self._owned_members.append(member)
                if identity is not None:
                    identity._member_owner = self
        if owned:
            raise ValueError(f"member {member.name!r} already has an owner")
        if dispose_now:
            member.dispose()
        return member

    @overload
    def _member(self, vm: _ReactiveMemberT, /) -> _ReactiveMemberT: ...

    @overload
    def _member(
        self, cls: builtins.type[_ReactiveMemberT], /, **options: Any
    ) -> _ReactiveMemberT: ...

    def _member(self, vm: Any, /, **options: Any) -> Any:
        """Register a member, which follows this VM's lifecycle, and return it (R11.1, R11.2).

        With a class, it constructs ``cls(**options, hub=..., dispatcher=...)``
        with this VM's services first. The member constructs after
        ``_on_construct``, destructs before ``_on_destruct`` in reverse order,
        and is disposed as :meth:`_own_member` says. A Constructed VM
        constructs it at once (R11.4). A member gets no parent link, and it
        leaves this VM when it reaches Disposed (R11.5).

        Raises:
            RuntimeError: When the member is this VM, has another owner or a
                container parent, or contains this VM. Nothing is registered.
        """
        return _members.register(self, vm, options)

    def _registered_members(self) -> list[ComponentVMBase]:
        """The members of this VM, or of the VM that this decorator wraps (R3.8, R11.1)."""
        return _members.registered_members(self)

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
        """End the transition: clear the guard, complete its waiters, then wake blocked calls.

        This thread wakes the calls itself. A wake queued for another drainer
        could wait for a thread that one of those calls blocks.
        """
        with self._lifecycle_lock:
            self._in_flight = False
            settlement = self._settlement
            self._settlement = None
            waiters = self._take_lifecycle_waiters_locked()
            publication, should_drain = self._enqueue_waiter_completion_locked(waiters)
        try:
            if publication is not None:
                self._await_lifecycle_publication(publication, should_drain)
        finally:
            if settlement is not None:
                # Release before wake (#1182).
                WAITS.release(settlement)
                settlement.set()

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
        completed: Future[None] = Future()
        with self._lifecycle_lock:
            status = self._status
            # A container whose Constructed state is committed but not yet
            # published is still in flight (spec/06 §5.1).
            if status is ConstructionStatus.CONSTRUCTING or self._construct_publication_pending:
                self._lifecycle_waiters.append(completed)
                return completed
        if status is ConstructionStatus.CONSTRUCTED:
            # As construct() of a Constructed VM: the forwarding decorators that
            # registered since are activated (R3.8, R4.3).
            activate_identity(self)
        if status in (ConstructionStatus.CONSTRUCTED, ConstructionStatus.DISPOSED):
            # A walk skips a Disposed child (spec/02 §6, ADR-0189).
            completed.set_result(None)
            return completed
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

    def _reaction_start_for_running_hook(self) -> Callable[[], None]:
        """The reaction starts of the construct walk that the running hook starts.

        The walk calls it before its commit step, holding no lock (R13.1 step 5,
        ADR-0484). It is bound to the hook's lease, as the commit step is. A
        failure fails the walk; one that comes after the hook returned has no
        caller, so it is logged too.
        """
        lease = self._active_hook_lease

        def start() -> None:
            try:
                self._start_reactions(lease)
            except Exception:
                if self._active_hook_lease is not lease:
                    self._log_late_failure(_CONSTRUCT)
                raise

        return start

    def _is_constructing(self) -> bool:
        """True from Constructing until Constructed is published (R12.10)."""
        with self._lifecycle_lock:
            return (
                self._status is ConstructionStatus.CONSTRUCTING
                or self._construct_publication_pending
            )

    # ── Reactions in the sequences (R13; vmx._reactive.reactions) ─────────────

    def _start_reactions(self, lease: _LifecycleHookLease | None = None) -> None:
        """R13.1 step 5: open the reaction scope and start the constructed-kind reactions.

        Once per construct. It does nothing for a walk that its hook or a
        disposal abandoned. A failing start stops the started reactions, last
        in first out, and fails the construct.
        """
        with self._lifecycle_lock:
            if (
                self._reaction_scope_open
                or self._status is not ConstructionStatus.CONSTRUCTING
                or not self._in_flight
                or self._child_transition_abandoned
                or self._reactive_disposal_started
                or (lease is not None and lease.walk_abandoned)
            ):
                return
            self._reaction_scope_open = True
            self._reactions_paused = False
        try:
            _reactions.start_constructed(self)
        except BaseException:
            self._stop_reactions()
            raise

    def _stop_reactions(self) -> None:
        """Close the reaction scope and stop the constructed-kind reactions (R12.7)."""
        self._reaction_scope_open = False
        _reactions.stop_constructed(self)

    def _commit_settled(self, transition: _Transition, *, has_caller: bool = True) -> None:
        """Publish the settled status; a construct first starts its reactions (R13.1 step 5).

        A start that fails rolls the construct back. Its error goes to the
        caller, or to the log when the construct has none any more.
        """
        if transition is _CONSTRUCT:
            try:
                self._start_reactions()
            except BaseException as error:
                self._set_status(transition.rollback, unless_abandoned=True)
                if has_caller or not isinstance(error, Exception):
                    raise
                self._log_late_failure(transition)
                return
        self._set_status(transition.settled, unless_abandoned=True)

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
                if _native.active:
                    # A computed that is read before the publication is fresh (R15.2).
                    _native.commit_status(self, ConstructionStatus.CONSTRUCTED)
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
        operation()
        # Registered after the call: the call can wait for an earlier
        # transition, whose end completes every waiter registered by then.
        with self._lifecycle_lock:
            if self._status is not ConstructionStatus.DISPOSED and (
                self._in_flight or not self._is_settled(self._status)
            ):
                self._lifecycle_waiters.append(waiter)
                return waiter
            publication, should_drain = self._enqueue_waiter_completion_locked([waiter])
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

    def _complete_deferred_lifecycle(self, future: Future[None], transition: _Transition) -> None:
        """Settle *transition* once *future*, the deferral of its hook, completes."""

        def settled(completed: Future[None]) -> None:
            def finalize(_scheduler: SchedulerBase, _state: object | None) -> None:
                stage: Callable[[], None] | None = None
                try:
                    if not self._take_deferred_completion(completed):
                        return
                    try:
                        completed.result()
                    except BaseException:
                        self._set_status(transition.rollback, unless_abandoned=True)
                        return
                    stage = self._take_next_stage(transition)
                    if stage is None:
                        self._commit_settled(transition, has_caller=False)
                finally:
                    if stage is None:
                        self._clear_in_flight()
                if stage is not None:
                    self._run_next_stage(transition, stage)

            self._dispatcher.foreground.schedule(finalize)

        self._await_deferred_completion(future, settled)

    # ── Member walks of construct and destruct (R13.1 step 4, R13.2 step 4) ───
    # A construct runs ``_on_construct``, then constructs the members; a
    # destruct destructs the members in reverse order, then runs
    # ``_on_destruct``. Both parts run in one hook unless the first one defers
    # its completion. Then the second part is the next stage, a hook of its
    # own, which runs once the deferral settled. Without a member, a
    # transition has one stage.

    def _construct_hook(self) -> None:
        self._on_construct()
        with self._lifecycle_lock:
            deferred = self._deferred_lifecycle_future is not None
        if not deferred and self._has_members_to_construct():
            self._construct_members()

    def _construct_members(self) -> None:
        self._complete_lifecycle_hook_after(
            _transition_container_children(_members.member_walk(self), construct=True)
        )

    def _has_members_to_construct(self) -> bool:
        """False once the member walk is over, which it is when there is no member (R11.4)."""
        with self._lifecycle_lock:
            if not self._member_walk_done and not self._registered_members():
                self._member_walk_done = True
            return not self._member_walk_done

    def _destruct_hook(self) -> None:
        self._on_destruct_pending = False
        members = self._registered_members()
        if members:
            self._complete_lifecycle_hook_after(
                _transition_container_children(reversed(members), construct=False)
            )
            with self._lifecycle_lock:
                self._on_destruct_pending = self._deferred_lifecycle_future is not None
            # A walk that a disposal stopped runs no hook after it (LIFE-015).
            if self._on_destruct_pending or self._is_disposed():
                return
        self._on_destruct()

    def _take_next_stage(self, transition: _Transition) -> Callable[[], None] | None:
        """The hook that *transition* still has to run after a deferral settled, or None."""
        if transition is _CONSTRUCT:
            return self._construct_members if self._has_members_to_construct() else None
        pending = self._on_destruct_pending
        self._on_destruct_pending = False
        return self._on_destruct if pending else None

    def _run_next_stage(self, transition: _Transition, stage: Callable[[], None]) -> None:
        """Run *stage* and settle *transition*, which clears the in-flight guard.

        ``_on_destruct`` of a background VM runs on the background scheduler
        (spec/11 §4). The lifecycle call returned long ago, so a failure is
        logged after the rollback.
        """
        if self._background and transition is _DESTRUCT:
            self._schedule_background_transition(transition, stage)
            return
        try:
            self._run_transition_inline(transition, stage)
        except Exception:
            self._log_late_failure(transition)

    @staticmethod
    def _log_late_failure(transition: _Transition) -> None:
        log_stream_fed_failure(
            _logger,
            f"ComponentVMBase.{transition.operation}",
            "the rest of a %s that waited for another view-model failed",
            transition.operation,
        )

    def _set_status(
        self,
        new_status: ConstructionStatus,
        *,
        unless_abandoned: bool = False,
        settles: bool = True,
    ) -> bool:
        """Admit a state change atomically, then publish it outside the state lock.

        Once the inline dispose cascade has started, no status other than
        Disposed commits (spec/02 §7.2, ADR-0175). With ``unless_abandoned``,
        a commit that follows a hook, or a deferred completion, publishes
        nothing once disposal has started (#755, #1167).

        A settled status ends the transition, unless ``settles`` is false.
        Another thread's lifecycle call then waits until the caller clears the
        in-flight guard (see :meth:`_admit_transition`).

        While native tracking is on, this VM's queued announcements go first
        (R9.8), and the transition is one write that holds the drain until its
        publication returns: ``status``, and ``is_constructed`` when it
        changes, commit under the lock right before the assignment, and settle
        after the lock is released (R15.2).
        """
        if new_status is ConstructionStatus.DESTRUCTING:
            # R13.2 step 2: the publication itself runs no reaction.
            self._reaction_scope_open = False
            self._reactions_paused = True
        elif new_status is ConstructionStatus.DESTRUCTED and self._reaction_scope_open:
            # R13.1 step 5: a construct that rolls back after its starts (ADR-0484).
            self._stop_reactions()
        native = _native.active
        # Before the lifecycle lock: the holder of the drain can need the lock (R18.3).
        held = _native.enter_drain() if native else None
        transition: LibraryOperation | None = None
        previous: ConstructionStatus | None = None
        try:
            if native:
                _native.flush(self)
            with self._lifecycle_lock:
                if self._status is ConstructionStatus.DISPOSED or self._hook_admission_closed:
                    return False
                if unless_abandoned and self._child_transition_abandoned:
                    return False

                if native:
                    transition = _native.begin_status(self, new_status)
                previous = self._status
                self._status = new_status
                if new_status is ConstructionStatus.CONSTRUCTING:
                    self._member_walk_done = False
                # The publication starts: a committed Constructed is no longer
                # pending, so subscribers observe a completed transition.
                self._construct_publication_pending = False
                if settles and self._is_settled(new_status):
                    self._settlement = threading.Event()
                    WAITS.acquire(self._settlement, threading.get_ident())
                publication, should_drain = self._enqueue_lifecycle_publication_locked(new_status)

            self._await_lifecycle_publication(publication, should_drain)
            return True
        finally:
            if transition is not None:
                _native.end_status(transition)
            if held is not None:
                _native.leave_drain(held)
            if previous is not None:
                self._reactions_after(previous, new_status)

    def _reactions_after(
        self, previous: ConstructionStatus, new_status: ConstructionStatus
    ) -> None:
        """The reaction steps that follow a published status, also a publication that failed."""
        if new_status is ConstructionStatus.DESTRUCTED:
            _reactions.remove_construct_scoped(self)
        elif (
            new_status is ConstructionStatus.CONSTRUCTED
            and previous is ConstructionStatus.DESTRUCTING
            and not self._reactive_disposal_started
        ):
            # R13.2: a destruct that rolled back; the stopped reactions start again.
            self._reactions_paused = False
            self._reaction_scope_open = True
            _reactions.resume(self)

    def _restore_status_after_publication_failure(self, status: ConstructionStatus) -> None:
        # Gated like a rollback: once disposal started, the restore commits
        # nothing, and the VM's next status is Disposed (spec/02 §7.2).
        # The guard stays set until _fail_in_flight, so the restore settles nothing.
        try:
            self._set_status(status, unless_abandoned=True, settles=False)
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
                    if _native.active:
                        # R9.8, R15.2: a flush, then the delivery holds the drain.
                        _native.deliver_status(self, partial(_deliver_status, self, status))
                    else:
                        _deliver_status(self, status)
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
