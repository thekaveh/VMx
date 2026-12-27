"""TokenPagedComposition — accumulated, forward-only token pagination."""

from __future__ import annotations

from collections.abc import Awaitable, Callable, Iterable, Sequence
from functools import partial
from typing import Generic, TypeVar

import reactivex as rx
from reactivex.subject import Subject

from vmx._disposal import _run_disposal_steps
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.command_tracking import mark_library_command
from vmx._reactive.graph import ReactiveNode
from vmx._subscriber_failures import FanOutSubject
from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.components._container_helpers import compensate_auto_construct
from vmx.components.base import _ComponentVMBase
from vmx.lifecycle.status import ConstructionStatus

TVM = TypeVar("TVM")
TToken = TypeVar("TToken")

FetchNext = Callable[[TToken | None], Awaitable[tuple[Sequence[TVM], TToken | None]]]
PagesEqual = Callable[[Sequence[TVM], Sequence[TVM]], bool]
CleanupItem = Callable[[TVM], None]


class TokenPagedComposition(Generic[TVM, TToken]):
    """Accumulates pages fetched by an opaque forward-only token.

    The caller owns the items: the composition never disposes an item (spec 21 §6.2,
    ADR-0273). With `cleanup_item`, the composition hands each item it releases to the
    callback, once (ADR-0301).
    """

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(
        self,
        fetch_next: FetchNext[TToken, TVM],
        *,
        auto_construct_on_add: bool = False,
        pages_equal: PagesEqual[TVM] | None = None,
        cleanup_item: CleanupItem[TVM] | None = None,
    ) -> None:
        self._fetch_next = fetch_next
        self._auto_construct_on_add = auto_construct_on_add
        self._cleanup_item = cleanup_item
        self._pages_equal = pages_equal or (lambda left, right: list(left) == list(right))
        self._items: list[TVM] = []
        self._current_token: TToken | None = None
        self._loaded_once = False
        self._operation_generation = 0
        self._disposed = False
        self._collection_changed: Subject[CollectionChangedEvent] = FanOutSubject()
        self._property_changed: Subject[str] = FanOutSubject()
        self._command_changed: Subject[None] = Subject()
        self._load_more_command = mark_library_command(
            AsyncRelayCommand.builder()
            .predicate(lambda: self.has_more and not self._disposed)
            .triggers(self._command_changed)
            .task(self._load_more)
            .build()
        )
        self._refresh_command = mark_library_command(
            AsyncRelayCommand.builder()
            .predicate(lambda: not self._disposed)
            .triggers(self._command_changed)
            .task(self._refresh)
            .build()
        )

    # items, current_token and has_more are native nodes of registered reactive
    # state (R15.1).

    @property
    def items(self) -> list[TVM]:
        if _native.active:
            _native.track_object(self, "items")
        return list(self._items)

    @property
    def current_token(self) -> TToken | None:
        if _native.active:
            _native.track_object(self, "current_token")
        return self._current_token

    @property
    def has_more(self) -> bool:
        if _native.active:
            _native.track_object(self, "has_more")
        return not self._loaded_once or self._current_token is not None

    @property
    def load_more_command(self) -> AsyncRelayCommand:
        return self._load_more_command

    @property
    def refresh_command(self) -> AsyncRelayCommand:
        return self._refresh_command

    def restore(self, items: Iterable[TVM], next_token: TToken | None) -> None:
        """Replace the accumulator with a copy of *items*, and the token with *next_token*.

        It fetches nothing. The pager then counts as loaded, so ``has_more`` tells whether
        *next_token* is a token. A load or refresh in flight is superseded: its page is not
        committed. The items are not auto-constructed. With `cleanup_item`, the pager owns each
        given item as it owns a fetched one, so do not pass an item that it still holds. After
        ``dispose()`` nothing changes and the given items are only released (spec 21 §6.2,
        ADR-0454).
        """
        if _native.active:
            _native.mutate("restore()", partial(self.__restore, items, next_token))
            return
        self.__restore(items, next_token)

    def reset(self) -> None:
        """Return to the never-loaded state: no items, no token, and ``has_more`` is true.

        It fetches nothing, and it supersedes a load or refresh in flight as :meth:`restore`
        does. After ``dispose()`` it does nothing (spec 21 §6.2, ADR-0454).
        """
        if _native.active:
            _native.mutate("reset()", partial(self.__replace, [], None, loaded=False))
            return
        self.__replace([], None, loaded=False)

    @property
    def on_collection_changed(self) -> rx.Observable[CollectionChangedEvent]:
        return completes_after_dispose(self._collection_changed)

    @property
    def on_property_changed(self) -> rx.Observable[str]:
        return completes_after_dispose(self._property_changed)

    async def _load_more(self) -> None:
        # A refresh or another load can commit a terminal token after this
        # command was admitted. Such a load is not an operation start: it
        # fetches nothing and supersedes nothing (spec 21 §6.2, ADR-0169).
        if self._disposed or not self.has_more:
            return
        self._operation_generation += 1
        generation = self._operation_generation
        page, next_token = await self._fetch_next(self._current_token)
        additions = list(page)
        committed = False
        try:
            if self._disposed or generation != self._operation_generation:
                return
            self._construct_if_needed(additions, generation)
            if self._disposed or generation != self._operation_generation:
                return
            committed = True
            self._items.extend(additions)
            self._current_token = next_token
            self._loaded_once = True
            # A page with no items mutates nothing, so it publishes no Reset; the
            # property notifications and the command signal still follow (spec/21 §6.2, ADR-0287).
            self.__publish(self._notify_reset if additions else self._notify_properties)
        finally:
            # A fetched page that this operation did not commit is released (ADR-0301).
            if not committed:
                self._cleanup(additions)

    async def _refresh(self) -> None:
        if self._disposed:
            return
        self._operation_generation += 1
        generation = self._operation_generation
        page, next_token = await self._fetch_next(None)
        fresh = list(page)
        # The items this operation releases: the fetched page, unless the refresh commits
        # it, in which case the displaced accumulator (ADR-0301).
        released: list[TVM] = fresh
        try:
            if self._disposed or generation != self._operation_generation:
                return
            head = self._items[: len(fresh)]
            head_matches = self._pages_equal(fresh, head) and len(head) == len(fresh)
            # items and current_token must describe one loaded prefix (spec 21 §6.2,
            # ADR-0136). A matching page as long as the accumulator refreshes its
            # continuation; a shorter matching non-terminal page keeps the prior one,
            # because its token addresses items the accumulator already holds.
            same_length = len(fresh) == len(self._items)
            retain = head_matches and (same_length or (len(fresh) > 0 and next_token is not None))
            if not retain:
                self._construct_if_needed(fresh, generation)
            if self._disposed or generation != self._operation_generation:
                return
            if not retain:
                released = list(self._items)
                self._items = fresh
            if not retain or same_length:
                self._current_token = next_token
            self._loaded_once = True
            self.__publish(self._notify_properties if retain else self._notify_reset)
        finally:
            self._cleanup(released)

    def __restore(self, items: Iterable[TVM], next_token: TToken | None) -> None:
        # The copy comes first, so an iterable that raises changes nothing.
        self.__replace(list(items), next_token, loaded=True)

    def __replace(self, items: list[TVM], next_token: TToken | None, *, loaded: bool) -> None:
        # The items this operation releases: the displaced accumulator, or the given items
        # when the pager is disposed and holds none of them (ADR-0454).
        released = items
        try:
            if self._disposed:
                return
            self._operation_generation += 1
            released, self._items = self._items, items
            self._current_token = next_token
            self._loaded_once = loaded
            # An accumulator that was empty and stays empty is not mutated (ADR-0287).
            self.__publish(self._notify_reset if released or items else self._notify_properties)
        finally:
            self._cleanup(released)

    def _construct_if_needed(self, items: Sequence[TVM], generation: int) -> None:
        if not self._auto_construct_on_add:
            return
        constructed: list[tuple[_ComponentVMBase, ConstructionStatus]] = []
        try:
            for item in items:
                # A hook (pages_equal or an item's construct) may dispose this
                # composition or start a newer operation; stale work stops before
                # it constructs anything else (spec/21 §6).
                if self._disposed or generation != self._operation_generation:
                    return
                if isinstance(item, _ComponentVMBase) and not item.is_constructed:
                    original_status = item.status
                    item.construct()
                    constructed.append((item, original_status))
        except BaseException as original_error:
            # Destruct what this operation constructed, last first, back to
            # Destructed (spec/21 §6.2, ADR-0261). The first compensation failure
            # is the rollback failure, which keeps the original failure (ADR-0123).
            compensation_error: BaseException | None = None
            for child, original_status in reversed(constructed):
                error = compensate_auto_construct(child, original_status)
                if compensation_error is None:
                    compensation_error = error
            if compensation_error is not None:
                raise compensation_error from original_error
            raise

    # Best-effort and isolated, as CleanupValue (spec 23 §9): a failing callback skips
    # no later item and changes no outcome (spec 21 §6.2, ADR-0301 rule 5).
    def _cleanup(self, items: Sequence[TVM]) -> None:
        if self._cleanup_item is None:
            return
        for item in items:
            try:
                self._cleanup_item(item)
            except BaseException:
                pass

    def __publish(self, notify: Callable[[], None]) -> None:
        # R15.2: a committed page is one publication, which commits the native nodes
        # before it delivers. The load reports through its command's task, so a
        # failure of the drain does not fail it.
        if _native.active:
            with _native.publication(self, "items", "current_token", "has_more", stream_fed=True):
                notify()
            return
        notify()

    # Each step runs even when an earlier subscriber raises, so a failing subscriber
    # skips no later step (spec/21 §6.2, ADR-0239, ADR-0220 rule 1). The first
    # failure is re-raised after the last step (ADR-0191 rule 5). A subscriber that
    # disposes the composition stops the later steps.
    def _notify_reset(self) -> None:
        if self._disposed:
            return
        _run_disposal_steps(
            lambda: self._collection_changed.on_next(CollectionChangedEvent(action="reset")),
            self._notify_properties,
        )

    def _notify_properties(self) -> None:
        _run_disposal_steps(
            lambda: self._notify_property("items"),
            lambda: self._notify_property("current_token"),
            lambda: self._notify_property("has_more"),
            self._resignal_commands,
        )

    def _notify_property(self, name: str) -> None:
        if not self._disposed:
            self._property_changed.on_next(name)

    def _resignal_commands(self) -> None:
        if not self._disposed:
            self._command_changed.on_next(None)

    def dispose(self) -> None:
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def __dispose(self) -> None:
        if self._disposed:
            return
        self._disposed = True
        if _native.active:
            _native.release_object(self)
        # Taken once, here: a repeated dispose returned above, so each held item is released once.
        held = list(self._items)
        try:
            _run_disposal_steps(
                self._load_more_command.dispose,
                self._refresh_command.dispose,
                self._collection_changed.on_completed,
                self._collection_changed.dispose,
                self._property_changed.on_completed,
                self._property_changed.dispose,
                self._command_changed.on_completed,
                self._command_changed.dispose,
            )
        finally:
            self._cleanup(held)
