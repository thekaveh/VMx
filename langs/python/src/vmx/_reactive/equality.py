"""The equality of two errors of one node (proposal R16.2).

A node's own equality is user code; the graph calls it through
``graph.compare_values``, which gives it a defined context (R6.10). The
default equality is ``==`` (``operator.eq``), and Python ships no shallow
equality: ``==`` already compares lists and dicts item by item (§4.4).
"""

from __future__ import annotations


def errors_equal(a: BaseException | None, b: BaseException | None) -> bool:
    """True for the same error, or two errors with the same type and ``args`` (R16.2).

    A computed that fails with an equal error on every evaluation keeps one
    error state; another type or other ``args`` is a change. ``args`` that
    cannot be compared count as different.
    """
    if a is b:
        return True
    if a is None or b is None or type(a) is not type(b):
        return False
    try:
        return bool(a.args == b.args)
    except Exception:
        return False
