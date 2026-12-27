"""ChoiceState[T] — one value among N, with a select command and option rows.

:class:`ChoiceState` holds one current value among a fixed list of values, as a
segmented control or a group of option cards shows it. It is a standalone
helper: it publishes nothing on a message hub, and its owner forwards
:attr:`ChoiceState.current_changed` to its own property notification. See
spec/14-capabilities.md §5 and ADR-0449.
"""

from __future__ import annotations

import logging
from collections import deque
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from enum import Enum
from functools import partial
from typing import Final, Generic, TypeVar

from reactivex import Observable

from vmx._disposal import _run_disposal_steps
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.command_tracking import mark_library_command
from vmx._reactive.graph import ReactiveNode
from vmx._subscriber_failures import FanOutSubject, isolated
from vmx.commands.relay_command import RelayCommandOf

T = TypeVar("T")

_logger = logging.getLogger(__name__)


class _Unset(Enum):
    """Marks an omitted ``initial``, so that None stays a legal value."""

    UNSET = "unset"


_UNSET: Final = _Unset.UNSET


@dataclass(frozen=True)
class ChoiceOption(Generic[T]):
    """One option of a :class:`ChoiceState`: a value and how to show it."""

    #: The value, as it stands in :attr:`ChoiceState.values`.
    value: T
    #: The text of the option.
    label: str
    #: True for the row of :attr:`ChoiceState.current`.
    is_current: bool
    #: :meth:`ChoiceState.can_select` of the value.
    is_enabled: bool
    #: True for the row directly before the current one.
    is_before_current: bool
    #: True for the row directly after the current one.
    is_after_current: bool


class ChoiceState(Generic[T]):
    """One current value among a fixed list of values (spec/14 §5).

    *values* are the values, in order; the helper keeps a copy. *initial* is the
    value that is current at first, and the first value when it is omitted.
    *label* gives the text of a value, and is ``str`` by default. *enabled* tells
    whether a value can be selected; by default every value can.

    The constructor raises ``ValueError`` when *values* is empty or holds a value
    twice, or when *initial* is not one of the values.

    The helper does not observe what *enabled* reads. When that changes, the owner
    calls ``select_command.raise_can_execute_changed()`` and republishes its
    options property. Values are compared as ``in`` compares them. The helper is
    used from one thread and takes no locks.
    """

    # current and options are native nodes of registered reactive state (R15.1),
    # outside the R15.1 table (#2168 adds the rows). A selection is refused inside
    # an evaluation frame and runs untracked, with enabled() and the ``==`` of the
    # values (R5.7). It commits both nodes before it emits or queues its value (R15.2).

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(
        self,
        values: Sequence[T],
        *,
        initial: T | _Unset = _UNSET,
        label: Callable[[T], str] | None = None,
        enabled: Callable[[T], bool] | None = None,
    ) -> None:
        self._values = tuple(values)
        if not self._values:
            raise ValueError("ChoiceState needs at least one value")
        if any(self.__position(value) != index for index, value in enumerate(self._values)):
            raise ValueError("ChoiceState values must be distinct")
        # The position of the current value in _values.
        self._current = 0 if isinstance(initial, _Unset) else self.__position(initial)
        if self._current < 0:
            raise ValueError("the initial value of a ChoiceState must be one of its values")
        self._label: Callable[[T], str] = str if label is None else label
        self._enabled = enabled
        self._changes: FanOutSubject[T] = FanOutSubject()
        # Values waiting for delivery. A subscriber that selects while a value is
        # delivered queues its value behind that one.
        self._pending: deque[T] = deque()
        self._emitting = False
        self._disposed = False
        # Built on first read, so a helper whose command is never read holds no
        # trigger subscription and disposal creates none.
        self._select_command: RelayCommandOf[T] | None = None

    @property
    def values(self) -> tuple[T, ...]:
        """The values, in the order given to the constructor. It never changes."""
        return self._values

    @property
    def current(self) -> T:
        """The selected value: always one of :attr:`values`. Readable after :meth:`dispose`."""
        if _native.active:
            _native.track_object(self, "current")
        return self._values[self._current]

    @property
    def current_changed(self) -> Observable[T]:
        """Hot stream of the new :attr:`current`, one value per effective change.

        It replays nothing to a new subscriber, and completes on :meth:`dispose`.
        A subscriber that raises stays attached, and its failure is logged.
        """
        return isolated(
            completes_after_dispose(self._changes), _logger, "ChoiceState.current_changed"
        )

    @property
    def options(self) -> tuple[ChoiceOption[T], ...]:
        """One row for each value, in order, computed on each read.

        The rows of one read describe one current value.
        """
        if _native.active:
            _native.track_object(self, "options")
        current = self._current
        return tuple(
            ChoiceOption(
                value=value,
                label=self._label(value),
                is_current=index == current,
                is_enabled=self.can_select(value),
                is_before_current=index == current - 1,
                is_after_current=index == current + 1,
            )
            for index, value in enumerate(self._values)
        )

    @property
    def select_command(self) -> RelayCommandOf[T]:
        """Runs :meth:`select` when :meth:`can_select` is true for its parameter.

        This helper owns the command: :meth:`dispose` disposes it, and callers
        must not.
        """
        if self._select_command is None:
            # A command read after disposal is built without the disposed trigger
            # subject and disposed at once, so it is inert like the others (ADR-0068).
            builder = RelayCommandOf[T].builder().predicate(self.can_select).task(self.select)
            if not self._disposed:
                trigger: Observable[object] = self._changes
                builder = builder.triggers(trigger)
            self._select_command = mark_library_command(builder.build())
            if self._disposed:
                self._select_command.dispose()
        return self._select_command

    def can_select(self, value: T) -> bool:
        """Return whether *value* is one of :attr:`values` and is enabled.

        False after :meth:`dispose`. The current value can be selected too:
        :meth:`select` then does nothing.
        """
        return self.__selectable(value) >= 0

    def select(self, value: T) -> None:
        """Make *value* the current value and emit it.

        Does nothing when *value* is current already, when :meth:`can_select` is
        false for it, or after :meth:`dispose`.
        """
        if _native.active:
            _native.mutate("select()", partial(self.__select, value))
            return
        self.__select(value)

    def __select(self, value: T) -> None:
        position = self.__selectable(value)
        # enabled() is user code: it may have selected this value or disposed the helper.
        if position < 0 or self._disposed or position == self._current:
            return
        self._current = position
        if _native.active:
            with _native.publication(self, "current", "options"):
                self.__deliver(self._values[position])
            return
        self.__deliver(self._values[position])

    def dispose(self) -> None:
        """Dispose the select command if it was read, then complete :attr:`current_changed`.

        Both steps run, and the first failure is raised. :attr:`current` keeps its
        value, and :meth:`select` does nothing from then on. Idempotent.
        """
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def __dispose(self) -> None:
        if self._disposed:
            return
        self._disposed = True
        if _native.active:
            # No option is enabled from now on.
            _native.release_object(self, "options")
        self._pending.clear()
        command = self._select_command
        _run_disposal_steps(
            *(() if command is None else (command.dispose,)),
            self._changes.on_completed,
            self._changes.dispose,
        )

    # ── Internal helpers ─────────────────────────────────────────────────────

    def __position(self, value: T) -> int:
        """The position of *value* in the values, or -1."""
        for position, item in enumerate(self._values):
            if item is value or item == value:
                return position
        return -1

    def __selectable(self, value: T) -> int:
        """The position of *value* when it can be selected, or -1."""
        if self._disposed:
            return -1
        position = self.__position(value)
        if position < 0 or self._enabled is None or self._enabled(self._values[position]):
            return position
        return -1

    def __deliver(self, value: T) -> None:
        """Deliver *value* after the values already being delivered."""
        self._pending.append(value)
        if self._emitting:
            return
        self._emitting = True
        try:
            while self._pending:
                self._changes.on_next(self._pending.popleft())
        finally:
            self._emitting = False
            self._pending.clear()
