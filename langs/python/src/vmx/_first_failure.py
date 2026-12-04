"""Shared first-failure loop for the Python flavor.

A first-failure loop runs every step, even after one of them fails, keeps the
first failure and then raises or returns it. ADR-0171 sets the rule for change
delivery, ADR-0191 extends it to subscriber delivery and ADR-0220 extends it to
every notification step of a committed collection change.
"""

from __future__ import annotations

from collections.abc import Callable


def first_failure(*steps: Callable[[], object]) -> BaseException | None:
    """Run every step and return the first failure instead of raising it.

    The dictionary runs its key-view updates through this helper, so a
    raising key-view subscriber skips neither the other key view nor the
    dictionary's own events and hub message. The caller re-raises the failure
    after those (#1430).
    """
    failure: BaseException | None = None
    for step in steps:
        try:
            step()
        except BaseException as error:
            if failure is None:
                failure = error
    return failure


def run_every_step(*steps: Callable[[], object]) -> None:
    """Attempt every step and re-raise the first failure."""
    failure = first_failure(*steps)
    if failure is not None:
        raise failure
