"""DecoratorCommand — wraps a single inner command with pre/post + extra predicate.

See spec/04-commands.md §Decorators and ADR-0012.
"""

from __future__ import annotations

from collections.abc import Callable
from functools import partial
from typing import Any

from reactivex import Observable

from vmx._reactive import native as _native
from vmx._reactive.graph import in_frame
from vmx.commands._disposal_signal import DisposalSignal
from vmx.commands.protocols import Command, ReasonedCommand


class DecoratorCommand:
    """Wraps a single inner command with optional pre/post actions and a
    can-execute gate."""

    def __init__(
        self,
        inner: Command,
        pre_execute: Callable[[], None] | None = None,
        post_execute: Callable[[], None] | None = None,
        extra_predicate: Callable[[], bool] | None = None,
    ) -> None:
        self._inner = inner
        self._pre = pre_execute
        self._post = post_execute
        self._extra = extra_predicate
        self._disposed = False
        self._disposal = DisposalSignal()

    @property
    def can_execute_changed(self) -> Observable[None]:
        """The inner command's stream plus one notification at disposal.

        A subscriber of the inner command receives no disposal notification.
        The inner completion passes through (spec §8.4).
        """
        return self._disposal.wrap(self._inner.can_execute_changed)

    def can_execute(self, parameter: Any = None) -> bool:
        if self._disposed or not self._inner.can_execute(parameter):
            return False
        if self._extra is None:
            return not self._disposed
        try:
            allowed = self._extra()
        except Exception:
            return False
        # The extra predicate may dispose the decorator.
        return allowed and not self._disposed

    def blocked_reason(self, parameter: Any = None) -> str | None:
        """Return the inner command's reason (spec §8.2, ADR-0331).

        ``None`` when the decorator is disposed, without reading the inner command,
        and ``None`` when the inner reason read disposes it (spec §8.4).
        """
        if self._disposed:
            return None
        inner = self._inner
        reason = inner.blocked_reason(parameter) if isinstance(inner, ReasonedCommand) else None
        return None if self._disposed else reason

    def execute(self, parameter: Any = None) -> None:
        # Refused inside an evaluation frame, else untracked (R5.7).
        if _native.active and in_frame():
            _native.call("execute()", partial(DecoratorCommand.execute, self, parameter))
            return
        if not self.can_execute(parameter):
            return
        if self._pre is not None:
            self._pre()
        inner_error: BaseException | None = None
        try:
            # The pre-action may dispose the decorator: skip the inner command
            # but keep the admitted pre/post pair balanced (spec §8.4).
            if not self._disposed:
                self._inner.execute(parameter)
        except BaseException as error:
            inner_error = error
        # post runs once on every exit path, so that a "busy" flag set in
        # pre_execute always gets cleared; the inner failure wins (spec §8.4).
        try:
            if self._post is not None:
                self._post()
        except Exception:
            if inner_error is None:
                raise
        if inner_error is not None:
            raise inner_error

    def dispose(self) -> None:
        """Make the decorator inert (spec §8.4, ADR-0134). Idempotent.

        Notifies the decorator's ``can_execute_changed`` subscribers once, so
        a binding re-reads ``can_execute``. The inner command stays owned by
        its creator, and its own subscribers receive nothing.
        """
        if self._disposed:
            return
        self._disposed = True
        self._disposal.fire()
