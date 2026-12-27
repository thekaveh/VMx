"""CompositeCommand — aggregates N inner commands.

See spec/04-commands.md §Decorators and ADR-0012.
"""

from __future__ import annotations

from collections.abc import Sequence
from functools import partial
from typing import Any

import reactivex as rx
from reactivex import Observable

from vmx._reactive import command_tracking as _tracked
from vmx._reactive import native as _native
from vmx._reactive.graph import in_frame
from vmx.commands._disposal_signal import DisposalSignal
from vmx.commands.protocols import Command, ReasonedCommand


class CompositeCommand:
    """Aggregates N inner commands.

    - ``can_execute()`` returns True iff at least one inner returns True.
    - ``execute()`` invokes every inner whose ``can_execute`` is True.
    - ``can_execute_changed`` fires when any inner's stream fires.
    """

    def __init__(self, *inner: Command) -> None:
        self._inner: Sequence[Command] = inner
        self._disposed = False
        merged: Observable[None] = (
            rx.never() if not inner else rx.merge(*(c.can_execute_changed for c in inner))
        )
        # One more notification at disposal (spec §8.4).
        self._disposal = DisposalSignal("CompositeCommand", lambda: merged)
        self._can_execute_changed: Observable[None] = self._disposal.changes

    @property
    def can_execute_changed(self) -> Observable[None]:
        return self._can_execute_changed

    def can_execute(self, parameter: Any = None) -> bool:
        allowed = (
            not self._disposed
            and any(c.can_execute(parameter) for c in self._inner)
            and not self._disposed
        )
        # The composite has no predicate and no frame of its own (R10.7, R10.8).
        if _tracked.active:
            self._disposal.record()
        return allowed

    def blocked_reason(self, parameter: Any = None) -> str | None:
        """Return the first child's reason once no child can execute (spec §8.1, ADR-0331).

        ``None`` when the composite is disposed (no child is read) or can execute.
        Otherwise the first non-``None`` child reason, in child order.
        """
        if self._disposed or self.can_execute(parameter):
            return None
        for c in self._inner:
            if isinstance(c, ReasonedCommand):
                reason = c.blocked_reason(parameter)
                # A child's reason function may dispose the composite: read no later child then.
                if self._disposed:
                    return None
                if reason is not None:
                    return reason
        return None

    def execute(self, parameter: Any = None) -> None:
        # Refused inside an evaluation frame, else untracked (R5.7).
        if _native.active and in_frame():
            _native.call("execute()", partial(CompositeCommand.execute, self, parameter))
            return
        # A child may dispose the composite; no later child runs once disposal
        # is observed (spec §8.4, ADR-0134).
        for c in self._inner:
            if self._disposed:
                return
            if c.can_execute(parameter) and not self._disposed:
                c.execute(parameter)

    def dispose(self) -> None:
        """Make the composite inert (spec §8.4, ADR-0134). Idempotent.

        Notifies the composite's ``can_execute_changed`` subscribers once, so
        a binding re-reads ``can_execute``. The inner commands stay owned by
        their creator, and their own subscribers receive nothing. No internal
        subscriptions are held: ``can_execute_changed`` is a lazy
        ``rx.merge`` of the inner streams, which subscribers tear down when
        they unsubscribe.
        """
        if self._disposed:
            return
        self._disposed = True
        self._disposal.fire()
