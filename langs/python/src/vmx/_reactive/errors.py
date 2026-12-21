"""The errors of the reactive graph (proposal R16, §4.4).

They derive from :class:`RuntimeError`, the Python usage error. They stay
internal until the public surface lands (#2166).
"""

from __future__ import annotations


class ReactiveWriteError(RuntimeError):
    """A write, ``change()`` or an invalidation inside an evaluation frame (R6.2, R16.7)."""


class ReactiveCycleError(RuntimeError):
    """A node was read during its own evaluation (R16.8)."""


class ReactiveOverflowError(RuntimeError):
    """One drain processed one entry more often than the development bound allows (R9.6, R16.9)."""
