"""Message hub — Protocol and concrete implementation."""

from __future__ import annotations

import logging
import sys
from collections import deque
from collections.abc import Callable, Iterator
from contextlib import AbstractContextManager, contextmanager
from functools import partial
from threading import Condition, RLock, get_ident
from typing import Generic, Protocol, runtime_checkable

import reactivex as rx
from reactivex.abc import DisposableBase, ObserverBase
from reactivex.disposable import Disposable
from typing_extensions import TypeVar

from vmx._reactive import native as _native
from vmx._reactive.graph import is_tracking, untracked
from vmx._subscriber_failures import log_stream_fed_failure
from vmx._wait_for_graph import WAITS
from vmx.messages.protocols import Message

_logger = logging.getLogger(__name__)
# Stands in for the sender of a message that has no ``sender_object``. No route holds it.
_NO_SENDER: object = object()


# ``default=Message`` (PEP 696) makes a bare ``MessageHub`` or ``MessageHubProto``
# mean the ``Message`` parameterisation. Every type variable with a default uses
# ``typing_extensions.TypeVar`` on all supported Python versions (3.10 to 3.14),
# so one declaration covers them all; see ADR-0231.
TMessage = TypeVar("TMessage", bound=Message, contravariant=True, default=Message)


@runtime_checkable
class MessageHubProto(Protocol[TMessage]):
    """Hot pub/sub stream for IMessage events.

    Structural Protocol — any class that provides ``.messages`` and ``.send()``
    satisfies this interface without explicit inheritance.
    """

    @property
    def messages(self) -> rx.Observable[Message]:
        """Observable stream of all messages published to this hub."""
        ...

    def send(self, message: TMessage) -> None:
        """Publish *message* to all current subscribers."""
        ...


@runtime_checkable
class TransactionalMessageHubProto(MessageHubProto[TMessage], Protocol[TMessage]):
    """Additive capability for hubs that support message transactions."""

    def batch(self) -> AbstractContextManager[None]:
        """Return a synchronous, nestable message transaction scope."""
        ...


_THubMessage = TypeVar("_THubMessage", bound=Message, default=Message)


class _HubObserver(Protocol):
    """What the hub calls on one of its subscriptions: a value, then completion."""

    def on_next(self, value: Message) -> None: ...

    def on_completed(self) -> None: ...


def _complete_isolated(observer: _HubObserver) -> None:
    """Complete one hub subscriber; log a failure so the others still complete (spec/03 §3.6)."""
    try:
        observer.on_completed()
    except Exception:
        log_stream_fed_failure(
            _logger,
            "MessageHub.messages",
            "MessageHub subscriber raised on completion; isolating per spec/03 §3.6",
        )


class _IsolatedObserver:
    """One hub subscription: delivers to its observer and isolates its failures (HUB-007)."""

    __slots__ = ("observer",)

    def __init__(self, observer: _HubObserver) -> None:
        self.observer = observer

    def on_next(self, value: Message) -> None:
        try:
            self.observer.on_next(value)
        except Exception:
            # Isolate the failing subscriber (HUB-007): the exception is
            # swallowed so it cannot terminate the stream for other
            # subscribers (spec/03-messages.md §Subscriber resilience). It
            # is logged (not silently discarded) so the failure is still
            # observable to operators via the logging framework.
            log_stream_fed_failure(
                _logger,
                "MessageHub.messages",
                "MessageHub subscriber raised while handling %r; isolating per HUB-007",
                type(value).__name__,
            )


class _SenderObserver(_IsolatedObserver):
    """One sender-keyed subscription: isolated like a messages subscriber, joined at a count."""

    __slots__ = ("joined",)

    def __init__(self, observer: _HubObserver, joined: int) -> None:
        super().__init__(observer)
        # The hub's delivery count when the subscription joined. The route skips
        # the message being delivered at that count (spec/03 §3.7, rule 4).
        self.joined = joined


class _SenderRoute:
    """The subscriptions of one sender identity, replaced as a tuple under the hub's gate."""

    __slots__ = ("entries", "identity")

    def __init__(self, identity: object) -> None:
        # The route holds the identity, so the identity's id() stays unique while it exists.
        self.identity = identity
        self.entries: tuple[_SenderObserver, ...] = ()


class _SenderRouter:
    """The one hub subscription that feeds the sender-keyed routes (spec/03 §3.7)."""

    __slots__ = ("complete", "route")

    def __init__(self, route: Callable[[Message], None], complete: Callable[[], None]) -> None:
        self.route = route
        self.complete = complete

    def on_next(self, value: Message) -> None:
        self.route(value)

    def on_completed(self) -> None:
        self.complete()


class MessageHub(Generic[_THubMessage]):
    """Default hub.  Hot stream — no replay buffer.

    Subscriber-handler exceptions are isolated per-subscription so a raising
    handler does not terminate the stream for other subscribers (HUB-007).

    The development drain bound (spec/03 §3.3, ADR-0082 §2.4) is opt-in:
    ``development_diagnostics=None`` enables it only under ``python -X dev``
    (``sys.flags.dev_mode``), ``True`` enables it, and ``False`` disables it.
    """

    def __init__(self, *, development_diagnostics: bool | None = None) -> None:
        self._development_diagnostics: bool = (
            sys.flags.dev_mode if development_diagnostics is None else development_diagnostics
        )
        # The subscriber list is an immutable tuple that subscribe and
        # unsubscribe replace under ``_gate``. A drain reads it without a copy.
        self._observers: tuple[_IsolatedObserver, ...] = ()
        # Set when termination releases the subscriber list. A subscription
        # made after that completes only (ADR-0310).
        self._terminated = False
        self._messages: rx.Observable[Message] = rx.create(self._subscribe_safely)
        self._gate = Condition(RLock())
        self._pending: deque[Message] = deque()
        self._disposed: bool = False
        self._subject_termination_claimed = False
        self._drainer_thread: int | None = None
        self._batch_owner: int | None = None
        self._batch_depth = 0
        # Open borrowed scopes per borrower thread. A borrower owns the hub
        # with the batch owner and the drainer (spec/03 §4.2, ADR-0172).
        self._borrowers: dict[int, int] = {}
        # Sender-keyed routes (spec/03 §3.7). The router is one hub subscription,
        # attached while a route has a subscriber. The delivery count is the number
        # of messages the drain has taken for delivery.
        self._sender_routes: dict[int, _SenderRoute] = {}
        self._router: _IsolatedObserver | None = None
        self._delivery_count = 0

    def _foreign_owner_locked(self, caller: int) -> int | None:
        """Return the owner that *caller* waits for, or None when it can proceed.

        A wait names one owner: the batch owner, then the drainer, then a
        borrower other than the caller (spec/03 §4.1).
        """
        if self._batch_owner is not None and self._batch_owner != caller:
            return self._batch_owner
        if self._drainer_thread is not None and self._drainer_thread != caller:
            return self._drainer_thread
        return self._foreign_borrower_locked(caller)

    def _foreign_borrower_locked(self, caller: int) -> int | None:
        for borrower in self._borrowers:
            if borrower != caller:
                return borrower
        return None

    def _wait_for_owner_locked(self, caller: int, owner: int) -> bool:
        """Wait once for *owner*, or report that waiting would close a cycle.

        The wait records an edge to *owner* in the process-wide wait-for
        graph, so a cycle through hub, membership and ownership waits is
        visible (spec/03 §4.1, ADR-0172). The edge goes when the owner
        releases the hub, before the waiter wakes (``_wake_locked``).
        """
        if not WAITS.try_begin_owner_wait(self, caller=caller, owner=owner):
            return True
        try:
            self._gate.wait()
        finally:
            WAITS.end_wait(caller)
        return False

    def _wake_locked(self) -> None:
        """Remove edges to former owners, then wake every waiter (#1181).

        A waiter's edge stays only while the owner that it names still owns
        the hub. Once the hub is disposed, no waiter waits again.
        """
        owners: list[int] = []
        if not self._disposed:
            for owner in (self._batch_owner, self._drainer_thread):
                if owner is not None:
                    owners.append(owner)
            owners.extend(self._borrowers)
        WAITS.release_waiters(self, owners)
        self._gate.notify_all()

    @property
    def messages(self) -> rx.Observable[Message]:
        """Per HUB-007: wrap each subscription so exceptions are swallowed."""
        return self._messages

    def messages_from(self, sender: object) -> rx.Observable[Message]:
        """Return the messages whose sender is *sender*'s canonical identity (spec/03 §3.7).

        The identity is resolved once, when this is called. Each subscription gets
        such a message once, in the hub's order, and a message from another sender
        runs none of its code.
        """
        # Imported here: vmx.messages._sender imports vmx.components.base, which
        # imports the messages package that imports this module.
        from vmx.messages._sender import canonical_sender

        identity = canonical_sender(sender)

        def subscribe(observer: ObserverBase[Message], scheduler: object = None) -> DisposableBase:
            return self._subscribe_sender(identity, observer)

        return rx.create(subscribe)

    def _subscribe_safely(
        self,
        observer: ObserverBase[Message],
        scheduler: object = None,
    ) -> DisposableBase:
        entry = _IsolatedObserver(observer)
        with self._gate:
            terminated = self._terminated
            if not terminated:
                self._observers = (*self._observers, entry)
        if terminated:
            # A subscription made after termination completes only (ADR-0310).
            observer.on_completed()
            return Disposable()

        def unsubscribe() -> None:
            with self._gate:
                self._observers = tuple(item for item in self._observers if item is not entry)

        return Disposable(unsubscribe)

    def _subscribe_sender(
        self, identity: object, observer: ObserverBase[Message]
    ) -> DisposableBase:
        key = id(identity)
        with self._gate:
            entry = None if self._terminated else self._join_sender_locked(key, identity, observer)
        if entry is None:
            # A subscription made after termination completes only (ADR-0310).
            observer.on_completed()
            return Disposable()
        return Disposable(partial(self._leave_sender, key, entry))

    def _join_sender_locked(
        self, key: int, identity: object, observer: ObserverBase[Message]
    ) -> _SenderObserver:
        route = self._sender_routes.get(key)
        if route is None:
            route = _SenderRoute(identity)
            self._sender_routes[key] = route
        entry = _SenderObserver(observer, self._delivery_count)
        route.entries = (*route.entries, entry)
        if self._router is None:
            router = _IsolatedObserver(
                _SenderRouter(self._route_to_senders, self._complete_sender_routes)
            )
            self._router = router
            self._observers = (*self._observers, router)
        return entry

    def _leave_sender(self, key: int, entry: _SenderObserver) -> None:
        with self._gate:
            route = self._sender_routes.get(key)
            if route is None:
                return
            route.entries = tuple(item for item in route.entries if item is not entry)
            if route.entries:
                return
            del self._sender_routes[key]
            if not self._sender_routes and self._router is not None:
                router = self._router
                self._router = None
                self._observers = tuple(item for item in self._observers if item is not router)

    def _route_to_senders(self, message: Message) -> None:
        """Deliver *message* to the subscribers of its sender (spec/03 §3.7)."""
        sender = getattr(message, "sender_object", _NO_SENDER)
        route = self._sender_routes.get(id(sender))
        if route is None or route.identity is not sender:
            return
        delivery = self._delivery_count
        for entry in route.entries:
            # A subscription that joined during this delivery misses this message.
            if entry.joined < delivery:
                entry.on_next(message)

    def _complete_sender_routes(self) -> None:
        """Complete the sender-keyed subscribers when the hub terminates (spec/03 §3.7)."""
        with self._gate:
            entries = [entry for route in self._sender_routes.values() for entry in route.entries]
            self._sender_routes = {}
            self._router = None
        for entry in entries:
            _complete_isolated(entry.observer)

    def _keyed_sender_count_for_testing(self) -> int:
        with self._gate:
            return len(self._sender_routes)

    def _is_route_attached_for_testing(self) -> bool:
        with self._gate:
            return self._router is not None

    def send(self, message: _THubMessage) -> None:
        """Publish *message* synchronously to all current subscribers."""
        caller = get_ident()
        should_drain = False
        with self._gate:
            # A borrower's own send enqueues for the drain at its borrowed
            # scope's exit (spec/03 §4.2). Any other send waits for the
            # hub's owner, and enqueues only when that wait would close a
            # cycle (spec/03 §4, HUB-013).
            if caller not in self._borrowers:
                while not self._disposed:
                    owner = self._foreign_owner_locked(caller)
                    if owner is None or self._wait_for_owner_locked(caller, owner):
                        break
            if self._disposed:
                return
            self._pending.append(message)
            if self._batch_owner is not None or self._borrowers:
                return
            if self._drainer_thread is None:
                self._drainer_thread = caller
                should_drain = True
            elif self._drainer_thread == caller:
                return

        if should_drain:
            self._drain()

    @contextmanager
    def batch(self) -> Iterator[None]:
        """Defer messages until the outermost transaction scope exits."""
        caller = get_ident()
        entered = False
        borrowed = False
        with self._gate:
            if caller in self._borrowers:
                # A borrower's nested batch nests another borrowed scope.
                borrowed = True
            else:
                while not self._disposed:
                    owner = self._foreign_owner_locked(caller)
                    if owner is None:
                        break
                    if self._wait_for_owner_locked(caller, owner):
                        borrowed = True
                        break
            if not self._disposed:
                if borrowed:
                    self._borrowers[caller] = self._borrowers.get(caller, 0) + 1
                else:
                    self._batch_owner = caller
                    self._batch_depth += 1
                entered = True
        body_error: BaseException | None = None
        try:
            yield
        except BaseException as error:
            body_error = error
        should_drain = False
        should_terminate_subject = False
        if entered:
            with self._gate:
                if borrowed:
                    depth = self._borrowers[caller] - 1
                    if depth:
                        self._borrowers[caller] = depth
                    else:
                        del self._borrowers[caller]
                    released = depth == 0
                else:
                    self._batch_depth -= 1
                    released = self._batch_depth == 0
                    if released:
                        self._batch_owner = None
                # A borrower that exits its last borrowed scope wakes the
                # waiters even while other borrowers remain (spec/03 §4.2).
                if released:
                    if (
                        not self._disposed
                        and self._pending
                        and self._drainer_thread is None
                        and self._batch_owner is None
                        and not self._borrowers
                    ):
                        self._drainer_thread = caller
                        should_drain = True
                    elif (
                        self._disposed
                        and self._drainer_thread is None
                        and self._batch_owner is None
                        and not self._borrowers
                        and not self._subject_termination_claimed
                    ):
                        self._subject_termination_claimed = True
                        should_terminate_subject = True
                    self._wake_locked()
        drain_error: BaseException | None = None
        if should_drain:
            try:
                self._drain()
            except BaseException as error:
                drain_error = error
        if should_terminate_subject:
            self._terminate_subject()
        if body_error is not None:
            raise body_error
        if drain_error is not None:
            raise drain_error

    def _drain(self) -> None:
        # R5.8: while native tracking is on, a delivery runs untracked, so an observer
        # never records into the frame of the code that sent.
        if _native.active and is_tracking():
            untracked(self._drain)
            return
        caller = get_ident()
        delivered = 0
        message_types: set[str] = set()
        while True:
            stop_draining = False
            should_terminate_subject = False
            message: Message | None = None
            with self._gate:
                # Wait for open borrowed scopes only while messages are
                # queued. An empty queue releases the drain, and the last
                # borrowed scope's exit drains what its body enqueued. When
                # the wait would close a cycle, the drain goes to that exit
                # with its messages still queued (spec/03 §4.2).
                release_drain = False
                while self._pending and not self._disposed:
                    borrower = self._foreign_borrower_locked(caller)
                    if borrower is None:
                        break
                    if self._wait_for_owner_locked(caller, borrower):
                        release_drain = True
                        break
                if release_drain or self._disposed or not self._pending:
                    should_terminate_subject = self._release_drainer_locked()
                    stop_draining = True
                else:
                    message = self._pending.popleft()
                    self._delivery_count += 1
            if should_terminate_subject:
                self._terminate_subject()
            if stop_draining:
                return
            if self._development_diagnostics:
                assert message is not None
                message_types.add(type(message).__name__)
            try:
                assert message is not None
                # One read of the tuple: a subscriber added during this message
                # gets only the next one (HUB-002).
                for entry in self._observers:
                    entry.on_next(message)
            except BaseException:
                try:
                    self._abandon_pending()
                except BaseException:
                    pass  # Preserve the original delivery failure.
                raise
            if self._development_diagnostics:
                delivered += 1
                with self._gate:
                    has_pending = bool(self._pending)
                if delivered >= 10_000 and has_pending:
                    with self._gate:
                        message_types.update(type(item).__name__ for item in self._pending)
                    names = ", ".join(sorted(message_types))
                    cycle_error = RuntimeError(
                        "MessageHub drain exceeded 10000 messages; "
                        f"possible publish cycle involving: {names}"
                    )
                    self._abandon_pending()
                    raise cycle_error

    def _abandon_pending(self) -> None:
        should_terminate_subject = False
        with self._gate:
            self._pending.clear()
            should_terminate_subject = self._release_drainer_locked()
        if should_terminate_subject:
            self._terminate_subject()

    def _release_drainer_locked(self) -> bool:
        """Release the drainer and claim deferred subject termination.

        With a batch or borrowed scope still open, the exit of the last one
        completes the subject instead (spec/03 §4.2).
        """
        self._drainer_thread = None
        should_terminate_subject = (
            self._disposed
            and not self._subject_termination_claimed
            and self._batch_owner is None
            and not self._borrowers
        )
        if should_terminate_subject:
            self._subject_termination_claimed = True
        self._wake_locked()
        return should_terminate_subject

    def _terminate_subject(self) -> None:
        with self._gate:
            observers = self._observers
            self._observers = ()
            self._terminated = True
        for entry in observers:
            _complete_isolated(entry.observer)

    def dispose(self) -> None:
        """Complete the subscribers and release the subscriber list."""
        caller = get_ident()
        should_terminate_subject = False
        with self._gate:
            if self._disposed:
                return
            # A borrower's own dispose, and a dispose whose wait would close a
            # cycle, record terminal intent. The owner that releases the hub
            # last completes the subject (spec/03 §4 and §4.2).
            deferred = caller in self._borrowers
            while not deferred and not self._disposed:
                owner = self._foreign_owner_locked(caller)
                if owner is None:
                    break
                deferred = self._wait_for_owner_locked(caller, owner)
            if self._disposed:
                return
            self._disposed = True
            self._pending.clear()
            if not deferred and self._drainer_thread is None:
                self._subject_termination_claimed = True
                should_terminate_subject = True
            self._wake_locked()
        if should_terminate_subject:
            self._terminate_subject()
