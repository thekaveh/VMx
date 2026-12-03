"""Shared terminal-step helper for disposal paths across VMx packages."""

from __future__ import annotations

from collections.abc import Callable

from vmx._first_failure import run_every_step


def _run_disposal_steps(*steps: Callable[[], None]) -> None:
    """Attempt every terminal step and re-raise the first failure."""
    run_every_step(*steps)
