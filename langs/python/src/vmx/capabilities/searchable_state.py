"""SearchableState — debounced filter helper implementing ISearchable.

See spec/06-composite-vm.md §Search / filter and ADR-0014.
"""

from __future__ import annotations

import logging
from collections.abc import Callable, Iterable
from contextlib import suppress
from functools import partial
from typing import Generic, TypeVar

import reactivex as rx
from reactivex import Observable
from reactivex import operators as ops
from reactivex.abc import SchedulerBase
from reactivex.internal.exceptions import DisposedException
from reactivex.scheduler import TimeoutScheduler
from reactivex.subject import BehaviorSubject, Subject

from vmx._disposal import _run_disposal_steps
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import ReactiveNode, in_evaluation, untracked
from vmx._subscriber_failures import FanOutBehaviorSubject, isolated, log_stream_fed_failure
from vmx.capabilities.search import ISearchable

T = TypeVar("T")

_logger = logging.getLogger(__name__)

# Sentinel for "no first item": a legal None item must not read as "empty".
_NO_ITEM: object = object()


class SearchableState(ISearchable, Generic[T]):
    """Implements ISearchable with a debounced filter pipeline.

    Args:
        items: callable returning the current items to filter.
        predicate: filter function ``(item, term) -> bool``.
        debounce_seconds: debounce delay (default 1.0; pass 0 to disable).
        scheduler: optional scheduler for the debounce (default:
            TimeoutScheduler — required for real time delays; pass a
            TestScheduler in tests that exercise debounce timing).
        source_changes: optional payload-free invalidation stream. Each value
            immediately re-reads ``items`` with the current term. Completion or
            failure stops automatic refresh without terminating ``filtered``.
    """

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(
        self,
        items: Callable[[], Iterable[T]],
        predicate: Callable[[T, str], bool],
        debounce_seconds: float = 1.0,
        scheduler: SchedulerBase | None = None,
        source_changes: Observable[object] | None = None,
    ) -> None:
        self._items_source = items
        self._predicate = predicate
        self._term_subject: BehaviorSubject[str] = BehaviorSubject("")
        self._filtered_subject: BehaviorSubject[list[T]] = FanOutBehaviorSubject(
            self.__initial_filter("")
        )
        self._force_search: Subject[None] = Subject()
        self._disposed = False
        sched = scheduler or TimeoutScheduler()

        # Skip the seeded "" so construction starts no term debounce
        # (ADR-0198, SRCH-008); the constructor already emitted that snapshot.
        term_changes = self._term_subject.pipe(ops.skip(1))
        if debounce_seconds > 0:
            debounced = term_changes.pipe(ops.debounce(debounce_seconds, sched))
        else:
            debounced = term_changes

        force = self._force_search.pipe(ops.map(lambda _: self._term_subject.value))
        source = (
            source_changes.pipe(
                ops.map(lambda _: self._term_subject.value),
                ops.catch(self._isolate_source_failure),
            )
            if source_changes is not None
            else rx.empty()
        )
        recompute = rx.merge(debounced, force, source)
        self._subscription = recompute.subscribe(on_next=self.__recompute)

        # Close the initial snapshot/attach gap. This constructor-only first
        # value cannot be observed by callers; signals after attachment flow
        # through the merged subscription above. A failure here releases the
        # signal subscription before it reaches the caller, because the caller
        # never receives the helper to dispose (ADR-0232).
        if source_changes is not None:
            try:
                self._filtered_subject.on_next(self.__initial_filter(self._term_subject.value))
            except BaseException:
                with suppress(Exception):
                    if _native.active and in_evaluation():
                        self.__dispose()  # dispose() is refused there (R5.7).
                    else:
                        self.dispose()
                raise

    def __initial_filter(self, term: str) -> list[T]:
        # A frame that builds the helper does not depend on the items (R5.7).
        if _native.active:
            return untracked(partial(self._apply_filter, term))
        return self._apply_filter(term)

    # search_term is a native node of registered reactive state (R15.1);
    # ``filtered`` is a stream, not a node.

    @property
    def search_term(self) -> str:
        if _native.active:
            _native.track_object(self, "search_term")
        # After dispose the BehaviorSubject's value is None; keep the declared
        # str contract by reporting an empty term.
        if self._disposed:
            return ""
        return self._term_subject.value

    @search_term.setter
    def search_term(self, value: str) -> None:
        if _native.active:
            _native.mutate("search_term assignment", partial(self.__set_term, value))
            return
        self.__set_term(value)

    def __set_term(self, value: str) -> None:
        if self._disposed:
            return
        # Spec wording is "emission on a new value" — guard against no-op
        # re-sets so debounce + recompute don't fire when nothing changed.
        if value == self._term_subject.value:
            return
        # Before the subject, which stores the term and delivers it in one call.
        if _native.active:
            _native.commit_object(self, "search_term")
        self._term_subject.on_next(value)

    @property
    def filtered(self) -> Observable[list[T]]:
        # Sealed so subscribers can only subscribe — never ``on_next``/``dispose``
        # the internal BehaviorSubject (VMX-013). Replay of the current filtered
        # value is preserved (a fresh subscriber still receives the latest
        # snapshot on subscribe). A failing subscriber is logged and stays
        # attached (spec/03 §3.6, ADR-0191).
        return isolated(
            completes_after_dispose(self._filtered_subject), _logger, "SearchableState.filtered"
        )

    def can_search(self) -> bool:
        # next(iter(...), sentinel) materialises just one element instead of
        # the whole sequence; the dedicated sentinel keeps a legal None item
        # from reading as "empty" (C# uses .Any(), TS a for-loop probe).
        return next(iter(self._items_source()), _NO_ITEM) is not _NO_ITEM

    def search(self) -> None:
        if _native.active:
            _native.mutate("search()", self.__search)
            return
        self.__search()

    def __search(self) -> None:
        if self._disposed:
            return
        self._force_search.on_next(None)

    def _apply_filter(self, term: str) -> list[T]:
        return [item for item in self._items_source() if self._predicate(item, term)]

    def __recompute(self, term: str) -> None:
        # It runs untracked and holds the drain until ``filtered`` has delivered
        # (R5.8, R15.2). The debounce or the source can cause it, so a failure of
        # the drain does not reach them.
        if _native.active:
            _native.mutate(None, partial(self._emit_filtered, term), stream_fed=True)
            return
        self._emit_filtered(term)

    def _emit_filtered(self, term: str) -> None:
        # The debounce runs on a background Timer thread; dispose() can dispose
        # _filtered_subject between this callback's start and its on_next.
        # reactivex raises DisposedException on post-dispose on_next (unlike
        # rxjs's no-op), so drop that fault — a disposed searchable has no
        # observers to notify (parity with the C# guard).
        if self._disposed:
            return
        # A failing predicate or item supplier stops this recompute only:
        # ``filtered`` keeps its last snapshot, and the failure is logged
        # instead of reaching the setter, ``search()`` or a timer thread
        # (spec/03 §3.6, ADR-0191).
        try:
            snapshot = self._apply_filter(term)
        except Exception:
            log_stream_fed_failure(
                _logger,
                "SearchableState.filter",
                "SearchableState filter raised; keeping the last snapshot per ADR-0191",
            )
            return
        try:
            self._filtered_subject.on_next(snapshot)
        except DisposedException:
            pass

    @staticmethod
    def _isolate_source_failure(_error: Exception, _source: Observable[str]) -> Observable[str]:
        return rx.empty()

    def dispose(self) -> None:
        """Tear down internal subscriptions and complete the streams. Idempotent."""
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def __dispose(self) -> None:
        if self._disposed:
            return
        self._disposed = True
        if _native.active:
            # The term reads empty from here.
            _native.release_object(self, *(("search_term",) if self._term_subject.value else ()))
        _run_disposal_steps(
            self._subscription.dispose,
            self._term_subject.on_completed,
            self._term_subject.dispose,
            self._filtered_subject.on_completed,
            self._filtered_subject.dispose,
            self._force_search.on_completed,
            self._force_search.dispose,
        )
