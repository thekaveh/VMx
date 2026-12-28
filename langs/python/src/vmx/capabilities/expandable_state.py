"""ExpandableState — composition-friendly helper for expand/collapse.

See spec/05-component-vm.md §8 (IExpandable integration), ADR-0015 and
ADR-0159 (expansion commands).
"""

from __future__ import annotations

import logging
from collections import deque
from collections.abc import Callable
from threading import RLock

from reactivex import Observable

from vmx._disposal import _run_disposal_steps
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.command_tracking import mark_library_command
from vmx._reactive.graph import ReactiveNode
from vmx._subscriber_failures import FanOutSubject, isolated
from vmx.capabilities.expansion import (
    ICollapsible,
    IExpandable,
    IExpansionTogglable,
)
from vmx.commands.relay_command import RelayCommand

_logger = logging.getLogger(__name__)


class ExpandableState(IExpandable, ICollapsible, IExpansionTogglable):
    """Bundle of IExpandable + ICollapsible + IExpansionTogglable with a
    change observable and the matching commands. Compose into VMs that want
    expand/collapse."""

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(self, initially_expanded: bool = False) -> None:
        self._is_expanded = initially_expanded
        self._changes: FanOutSubject[bool] = FanOutSubject()
        self._disposed = False
        # The changes that wait for delivery, in order. A change that a subscriber
        # makes while it receives a value waits here, so every subscriber receives
        # the changes in order (spec/05 §8). The lock also orders a change from
        # another thread. It is never held while a value is delivered.
        self._lock = RLock()
        self._pending: deque[bool] = deque()
        self._delivering = False
        # Built on first read (ADR-0159), so a helper whose commands are never
        # read holds no trigger subscriptions and disposal creates none.
        self._expand_command: RelayCommand | None = None
        self._collapse_command: RelayCommand | None = None
        self._toggle_expansion_command: RelayCommand | None = None

    # is_expanded is a native node of registered reactive state (R15.1). A change
    # is refused inside an evaluation frame (R5.7), and commits the node before
    # it delivers (R15.2).

    @property
    def is_expanded(self) -> bool:
        if _native.active:
            _native.track_object(self, "is_expanded")
        return self._is_expanded

    @property
    def is_expanded_changed(self) -> Observable[bool]:
        """Hot stream of the new :attr:`is_expanded`, one value per change.

        A change that a subscriber makes while it receives a value is delivered
        after that value has reached every subscriber (ADR-0474).
        """
        return isolated(
            completes_after_dispose(self._changes), _logger, "ExpandableState.is_expanded_changed"
        )

    @property
    def expand_command(self) -> RelayCommand:
        """Runs :meth:`expand` when :meth:`can_expand` is true.

        This helper owns the command: :meth:`dispose` disposes it, and callers
        must not.
        """
        if self._expand_command is None:
            self._expand_command = self._build_command(self.can_expand, self.expand)
        return self._expand_command

    @property
    def collapse_command(self) -> RelayCommand:
        """Runs :meth:`collapse` when :meth:`can_collapse` is true.

        This helper owns the command: :meth:`dispose` disposes it, and callers
        must not.
        """
        if self._collapse_command is None:
            self._collapse_command = self._build_command(self.can_collapse, self.collapse)
        return self._collapse_command

    @property
    def toggle_expansion_command(self) -> RelayCommand:
        """Runs :meth:`toggle_expansion` when :meth:`can_toggle_expansion` is true.

        This helper owns the command: :meth:`dispose` disposes it, and callers
        must not.
        """
        if self._toggle_expansion_command is None:
            self._toggle_expansion_command = self._build_command(
                self.can_toggle_expansion, self.toggle_expansion
            )
        return self._toggle_expansion_command

    def can_expand(self) -> bool:
        if _native.active:
            _native.track_object(self, "is_expanded")
        return not self._is_expanded

    def expand(self) -> None:
        self.__set_expansion("expand()", True)

    def can_collapse(self) -> bool:
        if _native.active:
            _native.track_object(self, "is_expanded")
        return self._is_expanded

    def collapse(self) -> None:
        self.__set_expansion("collapse()", False)

    def can_toggle_expansion(self) -> bool:
        return True

    def toggle_expansion(self) -> None:
        if self._is_expanded:
            self.collapse()
        else:
            self.expand()

    def set_expanded(self, expanded: bool) -> None:
        """Sets the expansion to ``expanded``: true runs :meth:`expand`, false
        runs :meth:`collapse`.

        A call with the current value changes nothing: it emits no
        ``is_expanded_changed`` value and no command ``can_execute_changed``.
        After :meth:`dispose` the call does nothing. ``is_expanded`` stays
        read-only; this method is not a property setter.
        """
        if expanded:
            self.expand()
        else:
            self.collapse()

    def dispose(self) -> None:
        """Dispose the commands that were read, then complete and dispose the
        change observable. Idempotent."""
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def __dispose(self) -> None:
        with self._lock:
            if self._disposed:
                return
            self._disposed = True
            self._pending.clear()
        if _native.active:
            _native.release_object(self)
        # A raising observer must not skip a later step (#768).
        commands = (
            self._expand_command,
            self._collapse_command,
            self._toggle_expansion_command,
        )
        _run_disposal_steps(
            *(command.dispose for command in commands if command is not None),
            self._changes.on_completed,
            self._changes.dispose,
        )

    def __set_expansion(self, operation: str, expanded: bool) -> None:
        if _native.active:
            _native.refuse(operation)
        with self._lock:
            if self._disposed or self._is_expanded == expanded:
                return
            self._is_expanded = expanded
            self._pending.append(expanded)
        if _native.active:
            with _native.publication(self, "is_expanded"):
                self.__deliver_pending()
            return
        self.__deliver_pending()

    def __deliver_pending(self) -> None:
        """Deliver the waiting changes in order, unless another call already does."""
        while True:
            with self._lock:
                if self._delivering or not self._pending:
                    return
                self._delivering = True
                expanded = self._pending.popleft()
            try:
                self._changes.on_next(expanded)
            finally:
                with self._lock:
                    self._delivering = False

    def _build_command(
        self, predicate: Callable[[], bool], task: Callable[[], None]
    ) -> RelayCommand:
        # A command read after disposal is built without the disposed trigger
        # subject and disposed at once, so it is inert like the others (ADR-0068).
        builder = RelayCommand.builder().predicate(predicate).task(task)
        if not self._disposed:
            trigger: Observable[object] = self._changes
            builder = builder.triggers(trigger)
        command = mark_library_command(builder.build())
        if self._disposed:
            command.dispose()
        return command
