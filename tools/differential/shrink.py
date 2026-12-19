"""Reduce a failing trace to a short one that still fails the same way."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any


def shrink(trace: dict[str, Any], still_fails: Callable[[dict[str, Any]], bool]) -> dict[str, Any]:
    """Remove chunks of steps (halves, quarters, down to single steps) while the failure remains."""
    steps = list(trace["steps"])
    changed = True
    while changed:
        changed = False
        size = max(1, len(steps) // 2)
        while size >= 1:
            i = 0
            while i < len(steps):
                candidate = steps[:i] + steps[i + size :]
                if candidate and still_fails({**trace, "steps": candidate}):
                    steps = candidate
                    changed = True
                else:
                    i += size
            size //= 2
    return {**trace, "steps": steps}
