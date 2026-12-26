"""Child walk of a container: its children are constructed or destructed one at a time.

``transition_container_children`` is the walk that ``_transition_children`` and the
containers' construct hooks run. The walk-target lock records the view-model a walk
starts or joins, so a walk cycle is refused before it starts (ADR-0255).
"""

from __future__ import annotations

import threading
from collections.abc import Callable, Iterable
from concurrent.futures import Future
from typing import TYPE_CHECKING

from vmx.components.base import (
    _CHILD_WALK_FUTURES,
    _ComponentVMBase,
    _lifecycle_hook_is_running,
    _lifecycle_hook_owners,
)
from vmx.lifecycle.status import ConstructionStatus

if TYPE_CHECKING:
    from vmx.components.protocols import ComponentVMProto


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


def transition_container_children(
    children: Iterable[ComponentVMProto],
    *,
    construct: bool,
    after: Callable[[], None] | None = None,
    then: Iterable[ComponentVMProto] | None = None,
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

    ``then`` is a second list, walked after ``after``: the registered members
    of a container with a commit step (R13.1 step 4).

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
        raise RuntimeError("_transition_children must be called from a construct or destruct hook")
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
        nonlocal walked_all, iterator, after, then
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
                    if then is not None:
                        iterator, after, then = iter(then), None, None
                        walked_all = False
                        continue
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
                    pending = child._construct_future() if construct else child._destruct_future()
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
                        raise RuntimeError(f"child '{current.name}' did not reach {expected.name}")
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
