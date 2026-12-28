"""DiscriminatorVM — owns one active key with modal precedence helpers."""

from __future__ import annotations

from collections import deque
from functools import partial
from threading import RLock
from typing import Generic, TypeVar

import reactivex as rx
from reactivex.subject import Subject

from vmx._disposal import _run_disposal_steps
from vmx._disposal_scope import _DisposalScope
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import ReactiveNode

TKey = TypeVar("TKey")


class DiscriminatorVM(_DisposalScope, Generic[TKey]):
    """Small state VM for a single active discriminator key."""

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(self, initial: TKey) -> None:
        self._active_key = initial
        self._modal_stack: list[TKey] = []
        self._active_changed: Subject[TKey] = Subject()
        self._disposed = False
        # The key changes that wait for delivery, in order. A change that a subscriber
        # makes while it receives a key waits here, so every subscriber receives the
        # keys in order (ADR-0474, spec/22). The lock orders a change from another thread.
        self._lock = RLock()
        self._pending: deque[TKey] = deque()
        self._delivering = False

    # active_key and modal_depth are native nodes of registered reactive state
    # (R15.1). A mutation is refused inside an evaluation frame (R5.7), and
    # commits each node where its value changes, also when it emits nothing.

    @property
    def active_key(self) -> TKey:
        """Currently active key."""
        if _native.active:
            _native.track_object(self, "active_key")
        return self._active_key

    @property
    def active_changed(self) -> rx.Observable[TKey]:
        """Hot observable of active-key changes."""
        return completes_after_dispose(self._active_changed)

    @property
    def modal_depth(self) -> int:
        """Number of saved modal frames."""
        if _native.active:
            _native.track_object(self, "modal_depth")
        return len(self._modal_stack)

    def is_active(self, key: TKey) -> bool:
        """Return ``True`` when ``key`` is the active key."""
        if _native.active:
            _native.track_object(self, "active_key")
        return self._active_key == key

    def set_active_key(self, key: TKey) -> None:
        """Set the active key and abandon any saved modal history."""
        if _native.active:
            _native.mutate("set_active_key()", partial(self.__set_active_key, key))
            return
        self.__set_active_key(key)

    def __set_active_key(self, key: TKey) -> None:
        if self._disposed:
            return
        self.__empty_modal_stack()
        self._set_active_key_preserving_modals(key)

    def _set_active_key_preserving_modals(self, key: TKey) -> None:
        if key == self._active_key:
            return
        self._active_key = key
        if _native.active:
            with _native.publication(self, "active_key"):
                self._send_active_change(key)
            return
        self._send_active_change(key)

    def _send_active_change(self, key: TKey) -> None:
        with self._lock:
            self._pending.append(key)
        self._deliver_pending()

    def _deliver_pending(self) -> None:
        """Deliver the waiting key changes in order, unless another call already does."""
        while True:
            with self._lock:
                if self._delivering or not self._pending:
                    return
                self._delivering = True
                key = self._pending.popleft()
            try:
                self._active_changed.on_next(key)
            finally:
                with self._lock:
                    self._delivering = False

    def __empty_modal_stack(self) -> None:
        if _native.active and self._modal_stack:
            self._modal_stack.clear()
            _native.commit_object(self, "modal_depth")
            return
        self._modal_stack.clear()

    def modal_open(self, modal_key: TKey) -> None:
        """Activate ``modal_key`` and remember the previous active key."""
        if _native.active:
            _native.mutate("modal_open()", partial(self.__modal_open, modal_key))
            return
        self.__modal_open(modal_key)

    def __modal_open(self, modal_key: TKey) -> None:
        if self._disposed:
            return
        self._modal_stack.append(self._active_key)
        if _native.active:
            _native.commit_object(self, "modal_depth")
        self._set_active_key_preserving_modals(modal_key)

    def modal_close(self) -> None:
        """Restore the active key that preceded the most recent modal."""
        if _native.active:
            _native.mutate("modal_close()", self.__modal_close)
            return
        self.__modal_close()

    def __modal_close(self) -> None:
        if self._disposed or not self._modal_stack:
            return
        previous = self._modal_stack.pop()
        if _native.active:
            _native.commit_object(self, "modal_depth")
        self._set_active_key_preserving_modals(previous)

    def clear_modals(self) -> None:
        """Release all saved modal frames without changing the active key."""
        if _native.active:
            _native.refuse("clear_modals()")
        if self._disposed:
            return
        self.__empty_modal_stack()

    def dispose(self) -> None:
        """Complete the active-changed stream. Idempotent."""
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def __dispose(self) -> None:
        if self._disposed:
            return
        self._disposed = True
        # The key changes that wait are dropped (ADR-0474 §2).
        with self._lock:
            self._pending.clear()
        self.__empty_modal_stack()
        if _native.active:
            _native.release_object(self)
        # A raising completion observer must not skip the subject dispose (#768).
        _run_disposal_steps(self._active_changed.on_completed, self._active_changed.dispose)
