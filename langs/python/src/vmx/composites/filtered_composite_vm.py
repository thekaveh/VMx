"""FilteredCompositeVM — visible projection over a CompositeVM source."""

from __future__ import annotations

from collections.abc import Callable, Iterator
from enum import Enum
from typing import Any, Generic, TypeVar

import reactivex as rx
from reactivex.subject import Subject

from vmx._disposal import _run_disposal_steps
from vmx._late_subscription import completes_after_dispose
from vmx._subscriber_failures import FanOutSubject
from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.components.base import _ComponentVMBase
from vmx.composites.composite_vm import CompositeVM

VM = TypeVar("VM", bound=_ComponentVMBase)


class FilteredCursorPolicy(str, Enum):
    SNAP_TO_FIRST = "snap_to_first"
    CLEAR = "clear"
    PRESERVE_IF_VISIBLE = "preserve_if_visible"


class FilteredCompositeVM(Generic[VM]):
    """Maintains a filtered visible projection over a source composite.

    The view is also an observed paging source (spec/06 §9, spec/21 §5.5,
    ADR-0305). It enumerates as ``Visible``, and after each projection recompute
    it publishes one collection ``reset`` on ``on_collection_changed``, after
    ``Current`` is reconciled and before ``on_changed``. A change of ``Current``
    alone publishes no reset.

    An optional comparer, ``key`` with ``reverse``, orders the visible items.
    Items that compare equal keep source order (spec/06 §9, COMP-059).
    """

    def __init__(
        self,
        source: CompositeVM[VM],
        *,
        predicate: Callable[[VM], bool] | None = None,
        cursor_policy: FilteredCursorPolicy = FilteredCursorPolicy.SNAP_TO_FIRST,
        key: Callable[[VM], Any] | None = None,
        reverse: bool = False,
    ) -> None:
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
        self._subscription = source.on_collection_changed.subscribe(lambda _: self._recompute())
        try:
            self._recompute()
        except BaseException:
            # Detach before the failure propagates, so the unreachable filter
            # never runs again (#1324).
            self.dispose()
            raise

    @property
    def visible(self) -> tuple[VM, ...]:
        return tuple(self._visible)

    @property
    def visible_count(self) -> int:
        return len(self._visible)

    @property
    def current(self) -> VM | None:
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
        return iter(tuple(self._visible))

    def set_predicate(self, predicate: Callable[[VM], bool]) -> None:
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
        self._recompute()

    def set_key(self, key: Callable[[VM], Any] | None, *, reverse: bool = False) -> None:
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

    def set_current(self, item: VM | None) -> None:
        if self._disposed:
            return
        if item is not None and self._visible_index(item) < 0:
            raise ValueError("current must be None or a visible item")
        if self._current is item:
            return
        self._current = item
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
        if self._current is None or self._visible_index(self._current) < 0:
            if self._cursor_policy in (
                FilteredCursorPolicy.CLEAR,
                FilteredCursorPolicy.PRESERVE_IF_VISIBLE,
            ):
                self._current = None
            else:
                self._current = self._visible[0] if self._visible else None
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
        if self._disposed:
            return
        self._disposed = True
        _run_disposal_steps(
            self._subscription.dispose,
            self._changed.on_completed,
            self._changed.dispose,
            self._collection_changed.on_completed,
            self._collection_changed.dispose,
        )
