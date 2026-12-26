"""Members registered with an owner (registered reactive state, proposal R11; ADR-0236).

``ComponentVMBase._member`` registers a member: a view-model that follows its
owner's construct, destruct and dispose, joins the owner's activation and is
visited by the tree walks. It gets no parent link and no selection. The owner
keeps its members in ``_owned_members``, in registration order, together with
the view-models that ``_own_member`` registered for disposal only; the
``_lifecycle_member`` flag of a member's ownership identity tells them apart.
``_member_owner`` of the identity is the one owner link of both.

The owner's lifecycle lock guards its list, and ``_MEMBER_OWNER_LOCK`` the owner
links and the flags.
"""

from __future__ import annotations

import threading
from collections.abc import Iterator
from typing import TYPE_CHECKING, Any

from vmx._reactive.activation import activate_attached
from vmx._reactive.graph import assert_writable, untracked
from vmx.components._ownership import _exclusive_ownership_reservation_batch
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.lifecycle.status import ConstructionStatus

if TYPE_CHECKING:
    from vmx.components.base import ComponentVMBase

# Makes the owner check and the registration one step, so two owners on two
# threads never both register one member (ADR-0403). It is a leaf lock, taken
# inside the registering owner's lifecycle lock.
_MEMBER_OWNER_LOCK = threading.Lock()


def would_close_owner_cycle(owner: ComponentVMBase, identity: ComponentVMBase) -> bool:
    """True when *identity* is an owner above *owner*, at any depth (spec/02 §7.1, R11.3).

    From each view-model the walk goes up to the owner of its container, else
    to its parent in a hierarchy, else to the view-model that registered it.
    """
    cursor: ComponentVMBase | None = owner
    visited: set[int] = set()
    while cursor is not None and id(cursor) not in visited:
        visited.add(id(cursor))
        link = cursor._ownership_parent
        parent: ComponentVMBase | None = getattr(cursor, "_hierarchical_parent", None)
        if link is not None:
            cursor = link.owner._ownership_identity
        elif parent is not None:
            cursor = parent._ownership_identity
        else:
            cursor = cursor._member_owner
        if cursor is identity:
            return True
    return False


def registered_members(vm: ComponentVMBase) -> list[ComponentVMBase]:
    """A snapshot of the members of *vm*, in registration order (R11.1).

    A forwarding decorator answers with the members of the view-model it wraps
    (R3.8). A view-model that only ``_own_member`` registered is none.
    """
    owner = vm._ownership_identity
    # A walk can reach a view-model whose base initializer did not run.
    if not getattr(owner, "_owned_members", None):
        return []
    from vmx.components.base import ComponentVMBase

    with owner._lifecycle_lock:
        return [
            member
            for member in owner._owned_members
            if isinstance(member, ComponentVMBase) and member._ownership_identity._lifecycle_member
        ]


def is_registered_member(owner: ComponentVMBase, vm: object) -> bool:
    identity: ComponentVMBase | None = getattr(vm, "_ownership_identity", None)
    return identity is not None and identity._member_owner is owner and identity._lifecycle_member


def member_walk(owner: ComponentVMBase) -> Iterator[ComponentVMBase]:
    """The members that the construct of *owner* visits, in registration order (R13.1 step 4).

    A member that is registered while the walk runs is visited too, and one
    that is disposed meanwhile has left the list. In the locked section that
    finds none left, the walk is marked over: a later registration constructs
    its member at once (R11.4).
    """
    # Keyed by id but holding each member, so a freed member's id is not reused.
    visited: dict[int, ComponentVMBase] = {}
    while True:
        with owner._lifecycle_lock:
            pending = [m for m in registered_members(owner) if id(m) not in visited]
            if not pending:
                owner._member_walk_done = True
                return
        visited.update((id(member), member) for member in pending)
        yield from pending


def register(vm: ComponentVMBase, member: Any, options: dict[str, Any]) -> Any:
    """Register *member*, a view-model or a class to construct, with *vm* (R11.1, R11.2).

    A class is constructed with *options* and the owner's hub and dispatcher.
    The call runs untracked; inside an evaluation frame it raises
    ``ReactiveWriteError`` before it constructs anything (R5.7).
    """
    assert_writable("_member()")
    owner = vm._ownership_identity

    def run() -> Any:
        registered = member
        if isinstance(member, type):
            registered = member(**options, hub=owner._hub, dispatcher=owner._dispatcher)
        elif options:
            raise TypeError("_member() takes options only with a view-model class")
        _register(owner, registered)
        return registered

    return untracked(run)


def _register(owner: ComponentVMBase, member: ComponentVMBase) -> None:
    identity = member._ownership_identity
    if identity is owner:
        raise _refusal(owner, member, "a view-model cannot be its own member")
    if is_registered_member(owner, member):
        return
    if _disposal_started(owner):
        member.dispose()
        return
    if _disposal_started(identity):
        # R11.4: a view-model whose disposal started registers nothing.
        return
    with _exclusive_ownership_reservation_batch((member,)):
        construct_now = _admit(owner, member, identity)
    if construct_now is None:
        member.dispose()
        return
    # Trigger (c) of the activation (R4.2).
    activate_attached(owner, (member,))
    if construct_now:
        _construct(member)


def _admit(
    owner: ComponentVMBase, member: ComponentVMBase, identity: ComponentVMBase
) -> bool | None:
    """The refusals (R11.3) and the registration, under the identity's reservation.

    Return True when the owner constructs the member at once (R11.4), and None
    when the owner's disposal started meanwhile.
    """
    if (
        identity._ownership_parent is not None
        or getattr(identity, "_hierarchical_parent", None) is not None
    ):
        raise _refusal(owner, member, "it has a container parent")
    if would_close_owner_cycle(owner, identity):
        raise _refusal(owner, member, "it would close an owner cycle")
    with owner._lifecycle_lock, _MEMBER_OWNER_LOCK:
        if _disposal_started(owner):
            return None
        registered_by = identity._member_owner
        if registered_by is None:
            owner._owned_members.append(member)
        elif registered_by is not owner:
            raise _refusal(owner, member, "it already has an owner")
        # A view-model that ``_own_member`` registered here keeps its place.
        identity._member_owner = owner
        identity._lifecycle_member = True
        return owner._status is ConstructionStatus.CONSTRUCTED or (
            owner._status is ConstructionStatus.CONSTRUCTING and owner._member_walk_done
        )


def _construct(member: ComponentVMBase) -> None:
    """R11.4: construct a late member, unless its construct is in flight already (spec/02 §6.1)."""
    try:
        member.construct()
    except StatusTransitionError:
        if member._join_raced_transition(construct=True) is None:
            raise


def member_disposed(identity: ComponentVMBase) -> None:
    """R11.5: *identity* reached Disposed, so it leaves its owner, whoever disposed it.

    A view-model that only ``_own_member`` registered keeps its registration
    (ADR-0236 §2.1 rule 5).
    """
    owner = identity._member_owner
    if owner is None or not identity._lifecycle_member:
        return
    with owner._lifecycle_lock, _MEMBER_OWNER_LOCK:
        if identity._member_owner is not owner:
            return
        release_member(identity)
        owner._owned_members = [
            member
            for member in owner._owned_members
            if getattr(member, "_ownership_identity", None) is not identity
        ]


def release_member(identity: ComponentVMBase) -> None:
    """Clear the owner link of *identity*."""
    identity._member_owner = None
    identity._lifecycle_member = False


def _disposal_started(identity: ComponentVMBase) -> bool:
    return identity._reactive_disposal_started or identity._status is ConstructionStatus.DISPOSED


def _refusal(owner: ComponentVMBase, member: ComponentVMBase, reason: str) -> RuntimeError:
    return RuntimeError(f"cannot register {member.name!r} as a member of {owner.name!r}: {reason}")
