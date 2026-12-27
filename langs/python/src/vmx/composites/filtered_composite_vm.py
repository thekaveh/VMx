"""FilteredCompositeVM — visible projection over a CompositeVM source."""

from __future__ import annotations

import inspect
import warnings
from collections.abc import Callable, Iterator
from enum import Enum
from functools import partial
from typing import Any, Generic, TypeVar

import reactivex as rx
from reactivex.subject import Subject

from vmx._disposal import _run_disposal_steps
from vmx._disposal_scope import _DisposalScope
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import ReactiveNode, in_evaluation
from vmx._subscriber_failures import FanOutSubject
from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.components.base import _ComponentVMBase
from vmx.composites.composite_vm import CompositeVM

VM = TypeVar("VM", bound=_ComponentVMBase)


class FilteredCursorPolicy(str, Enum):
    """Cursor policy of a filtered view (spec/06 §9).

    ``PRESERVE_IF_VISIBLE`` is deprecated: it behaves exactly like ``CLEAR``
    (ADR-0443). Passing it to a view emits a ``DeprecationWarning``.
    """

    SNAP_TO_FIRST = "snap_to_first"
    CLEAR = "clear"
    PRESERVE_IF_VISIBLE = "preserve_if_visible"


def _warn_preserve_if_visible() -> None:
    # The warning names the first frame outside vmx and typing. A fixed
    # stacklevel would name library code, which Python hides by default, when
    # the scored view or an alias such as FilteredCompositeVM[ItemVM] runs the
    # constructor.
    level, frame = 1, inspect.currentframe()
    while frame is not None:
        if str(frame.f_globals.get("__name__")).partition(".")[0] not in ("vmx", "typing"):
            break
        level, frame = level + 1, frame.f_back
    warnings.warn(
        "FilteredCursorPolicy.PRESERVE_IF_VISIBLE behaves exactly like CLEAR "
        "and is deprecated; use FilteredCursorPolicy.CLEAR (ADR-0443)",
        DeprecationWarning,
        stacklevel=level,
    )


class FilteredCompositeVM(_DisposalScope, Generic[VM]):
    """Maintains a filtered visible projection over a source composite.

    The view is also an observed paging source (spec/06 §9, spec/21 §5.5,
    ADR-0305). It enumerates as ``Visible``, and after each projection recompute
    it publishes one collection ``reset`` on ``on_collection_changed``, after
    ``Current`` is reconciled and before ``on_changed``. A change of ``Current``
    alone publishes no reset.

    An optional comparer, ``key`` with ``reverse``, orders the visible items.
    Items that compare equal keep source order (spec/06 §9, COMP-059).
    """

    # The projection and current are native nodes of registered reactive state,
    # ``visible`` and ``current`` (R15.1). A mutation is one library operation:
    # it is refused inside an evaluation frame (R5.7), and commits the nodes
    # that it changes before it publishes (R15.2).

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(
        self,
        source: CompositeVM[VM],
        *,
        predicate: Callable[[VM], bool] | None = None,
        cursor_policy: FilteredCursorPolicy = FilteredCursorPolicy.SNAP_TO_FIRST,
        key: Callable[[VM], Any] | None = None,
        reverse: bool = False,
    ) -> None:
        if cursor_policy == FilteredCursorPolicy.PRESERVE_IF_VISIBLE:
            _warn_preserve_if_visible()
        self._source = source
        self._predicate = predicate or (lambda _: True)
        self._cursor_policy = cursor_policy
        self._key = key
        self._reverse = reverse
        self._wrap = False
        self._visible: list[VM] = []
        self._current: VM | None = None
        # Every subscriber gets each notification, even after one raises (spec/03 §3.6).
        self._changed: Subject[None] = FanOutSubject()
        self._collection_changed: Subject[CollectionChangedEvent] = FanOutSubject()
        self._disposed = False
        self._subscription = source.on_collection_changed.subscribe(
            lambda _: self.__source_changed()
        )
        try:
            if _native.active:
                # A frame that builds the view does not depend on the source (R5.7).
                _native.mutate(None, self._recompute)
            else:
                self._recompute()
        except BaseException:
            # Detach before the failure propagates, so the unreachable filter
            # never runs again (#1324).
            if _native.active and in_evaluation():
                self.__dispose()  # dispose() is refused there (R5.7).
            else:
                self.dispose()
            raise

    def __source_changed(self) -> None:
        # The source causes this, so a failure of the drain does not reach it.
        if _native.active:
            _native.mutate(None, self._recompute, stream_fed=True)
            return
        self._recompute()

    @property
    def visible(self) -> tuple[VM, ...]:
        if _native.active:
            _native.track_object(self, "visible")
        return tuple(self._visible)

    @property
    def visible_count(self) -> int:
        if _native.active:
            _native.track_object(self, "visible")
        return len(self._visible)

    @property
    def current(self) -> VM | None:
        if _native.active:
            _native.track_object(self, "current")
        return self._current

    @current.setter
    def current(self, value: VM | None) -> None:
        self.set_current(value)

    @property
    def wrap(self) -> bool:
        """Wraps next and previous at the visible ends (COMP-064)."""
        return self._wrap

    @wrap.setter
    def wrap(self, value: bool) -> None:
        # Setting wrap changes no Current and publishes no change (COMP-065).
        self._wrap = value

    @property
    def on_changed(self) -> rx.Observable[None]:
        return completes_after_dispose(self._changed)

    @property
    def on_collection_changed(self) -> rx.Observable[CollectionChangedEvent]:
        """Emits one ``reset`` after each projection recompute (ADR-0305)."""
        return completes_after_dispose(self._collection_changed)

    def __iter__(self) -> Iterator[VM]:
        if _native.active:
            _native.track_object(self, "visible")
        return iter(tuple(self._visible))

    def set_predicate(self, predicate: Callable[[VM], bool]) -> None:
        if _native.active:
            _native.mutate("set_predicate()", partial(self.__set_predicate, predicate))
            return
        self.__set_predicate(predicate)

    def __set_predicate(self, predicate: Callable[[VM], bool]) -> None:
        # A disposed projection stays frozen (disposal contract, DISP-006).
        if self._disposed:
            return
        # A throwing predicate leaves the previous predicate, projection, and
        # current in place: the projection is computed before anything is
        # assigned. A raising observer does not roll the predicate back.
        previous = self._predicate
        self._predicate = predicate
        try:
            visible = self._ordered_visible()
        except BaseException:
            self._predicate = previous
            raise
        self._recompute(visible)

    def refresh(self) -> None:
        """Reruns the current predicate over the source children (spec/06 §9).

        Use it when the predicate reads state outside the source composite. It
        reconciles ``Current`` by the cursor policy and publishes one ``reset``
        and one ``on_changed``, as ``set_predicate`` does. A disposed view changes
        nothing. A throwing predicate leaves ``Visible`` and ``Current`` unchanged
        and propagates the error.
        """
        if _native.active:
            _native.mutate("refresh()", self._recompute)
            return
        self._recompute()

    def set_key(self, key: Callable[[VM], Any] | None, *, reverse: bool = False) -> None:
        if _native.active:
            _native.mutate("set_key()", partial(self.__set_key, key, reverse))
            return
        self.__set_key(key, reverse)

    def __set_key(self, key: Callable[[VM], Any] | None, reverse: bool) -> None:
        # A disposed projection stays frozen (disposal contract, DISP-006).
        if self._disposed:
            return
        # A throwing comparer leaves the previous comparer, projection, and
        # current in place, as set_predicate does.
        previous_key, previous_reverse = self._key, self._reverse
        self._key, self._reverse = key, reverse
        try:
            visible = self._ordered_visible()
        except BaseException:
            self._key, self._reverse = previous_key, previous_reverse
            raise
        self._recompute(visible)

    # move_to_..._visible() changes nothing except through this method.
    def set_current(self, item: VM | None) -> None:
        if _native.active:
            _native.refuse("set_current()")
        if self._disposed:
            return
        if item is not None and self._visible_index(item) < 0:
            raise ValueError("current must be None or a visible item")
        if self._current is item:
            return
        self._current = item
        if _native.active:
            with _native.publication(self, "current"):
                self._changed.on_next(None)
            return
        self._changed.on_next(None)

    def move_to_next_visible(self) -> None:
        if self._disposed:
            return
        if not self._visible:
            self.set_current(None)
            return
        index = -1 if self._current is None else self._visible_index(self._current)
        if index < 0:
            self.set_current(self._visible[0])
            return
        last = len(self._visible) - 1
        target = (0 if self._wrap else index) if index == last else index + 1
        self.set_current(self._visible[target])

    def move_to_previous_visible(self) -> None:
        if self._disposed:
            return
        if not self._visible:
            self.set_current(None)
            return
        index = -1 if self._current is None else self._visible_index(self._current)
        if index < 0:
            self.set_current(self._visible[0])
            return
        target = (len(self._visible) - 1 if self._wrap else index) if index == 0 else index - 1
        self.set_current(self._visible[target])

    def move_to_first_visible(self) -> None:
        if self._disposed:
            return
        if not self._visible:
            self.set_current(None)
            return
        self.set_current(self._visible[0])

    def move_to_last_visible(self) -> None:
        if self._disposed:
            return
        if not self._visible:
            self.set_current(None)
            return
        self.set_current(self._visible[-1])

    def _ordered_visible(self) -> list[VM]:
        items = [item for item in self._source if self._predicate(item)]
        if self._key is not None:
            # list.sort is stable, also with reverse=True, so equal items keep source order.
            items.sort(key=self._key, reverse=self._reverse)
        return items

    def _recompute(self, visible: list[VM] | None = None) -> None:
        if self._disposed:
            return
        self._visible = self._ordered_visible() if visible is None else visible
        previous = self._current
        if self._current is None or self._visible_index(self._current) < 0:
            if self._cursor_policy in (
                FilteredCursorPolicy.CLEAR,
                FilteredCursorPolicy.PRESERVE_IF_VISIBLE,
            ):
                self._current = None
            else:
                self._current = self._visible[0] if self._visible else None
        if _native.active:
            _native.commit_object(
                self, "visible", *(("current",) if self._current is not previous else ())
            )
        # Both steps run even when a subscriber of the first raises; the first failure is
        # re-raised after the second (spec/06 §9, #2784).
        _run_disposal_steps(self._publish_reset, self._publish_changed)

    def _publish_reset(self) -> None:
        # A subscriber can dispose the view, so each step checks it.
        if not self._disposed:
            self._collection_changed.on_next(CollectionChangedEvent(action="reset"))

    def _publish_changed(self) -> None:
        if not self._disposed:
            self._changed.on_next(None)

    def _visible_index(self, item: VM) -> int:
        return next(
            (index for index, candidate in enumerate(self._visible) if candidate is item),
            -1,
        )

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
        _run_disposal_steps(
            self._subscription.dispose,
            self._changed.on_completed,
            self._changed.dispose,
            self._collection_changed.on_completed,
            self._collection_changed.dispose,
        )
