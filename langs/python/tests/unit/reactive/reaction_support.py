"""Test support for reactions (R12, R13, R17).

``Host`` is a view-model with registered state and the logging hooks of
``member_support``. :func:`stream_fed` lists the errors that the graph logged.
"""

from __future__ import annotations

import gc
import weakref
from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.member_support import _Hooks
from tests.unit.reactive.vm_support import services
from vmx._reactive.graph import untracked
from vmx._reactive.registration import StateWriter
from vmx.components.component_vm import ComponentVM
from vmx.services.message_hub import MessageHub


class Host(_Hooks, ComponentVM):
    """State ``n``, ``other`` and ``mode``; ``set`` writes them; the hooks log their steps."""

    n: int
    other: int
    mode: str

    def __init__(self, hub: MessageHub | None = None, name: str = "host", **options: Any) -> None:
        log: list[str] = options.pop("log", [])
        super().__init__(log=log, name=name, **{**services(hub), **options})
        self.set: StateWriter = self._observable(n=0, other=0, mode="a")

    def _on_construct(self) -> None:
        self._step("construct")

    def _on_destruct(self) -> None:
        self._step("destruct")

    def _on_dispose(self) -> None:
        self._step("dispose")

    @property
    def state(self) -> str:
        """The status name, read untracked."""
        return untracked(lambda: self.status.name)

    def track(self, label: str, read: Callable[[], object]) -> Callable[[], None]:
        """An effect that logs ``<label>+<value>`` at a run, ``<label>-<value>`` at its cleanup."""

        def run() -> Callable[[], None]:
            value = read()
            self.log.append(f"{label}+{value}")
            return lambda: self.log.append(f"{label}-{value}")

        return self._effect(run)

    def set_up(self, label: str) -> Callable[[], None]:
        """A setup that logs ``<label>+`` at a start and ``<label>-`` at its release."""

        def setup() -> Callable[[], None]:
            self.log.append(f"{label}+")
            return lambda: self.log.append(f"{label}-")

        return self._while_constructed(setup)


def stream_fed(caplog: pytest.LogCaptureFixture) -> list[str]:
    """The errors on the stream-fed route of the graph, in order; the log is cleared."""
    errors = [
        str(record.exc_info[1])
        for record in caplog.records
        if record.name == "vmx._reactive.graph" and record.exc_info
    ]
    caplog.clear()
    return errors


def is_collected(ref: weakref.ref[Any]) -> bool:
    gc.collect()
    return ref() is None
