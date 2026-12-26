"""The equality of two errors of one node (proposal R16.2), and the structural equality of the
development diagnostics (R19.1, R19.8).

A node's own equality is user code; the graph calls it through
``graph.compare_values``, which gives it a defined context (R6.10). The
default equality is ``==`` (``operator.eq``), and Python ships no shallow
equality: ``==`` already compares lists and dicts item by item (§4.4).
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence, Set
from types import FunctionType, MethodType
from typing import Any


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


#: A pair of objects at this depth is not compared any more (R19.1).
_DEPTH_LIMIT = 32
#: Types with items or fields that compare by ``==``: their items are values.
_PLAIN = (str, bytes, bytearray, range, int, float, complex)


def structurally_equal(a: object, b: object) -> bool:
    """Deep equality for the development diagnostics (R19.1, R19.8).

    Two objects need the same type. Sequences compare item by item, mappings by
    key and then each value, sets by members, functions by their code, and any
    other object by ``vars()``, or by ``==`` when it has no ``__dict__``. A
    pair that is being compared counts as equal, so back references end. A pair
    at the depth limit counts as different.
    """
    return _same(a, b, 0, {})


def _same(a: Any, b: Any, depth: int, pairs: dict[tuple[int, int], tuple[object, object]]) -> bool:
    if a is b:
        return True
    if type(a) is not type(b):
        return False
    if isinstance(a, FunctionType):
        return bool(a.__code__ == b.__code__)
    if isinstance(a, _PLAIN):
        return bool(a == b)
    if depth >= _DEPTH_LIMIT:
        return False
    pair = (id(a), id(b))
    if pair in pairs:
        return True
    pairs[pair] = (a, b)  # The objects stay alive, so their ids stay theirs.

    def same(x: object, y: object) -> bool:
        return _same(x, y, depth + 1, pairs)

    if isinstance(a, MethodType):
        return same(a.__func__, b.__func__) and same(a.__self__, b.__self__)
    if isinstance(a, Mapping):
        return len(a) == len(b) and all(
            key in b and same(value, b[key]) for key, value in a.items()
        )
    if isinstance(a, Set):
        return len(a) == len(b) and all(member in b for member in a)
    if isinstance(a, Sequence):
        return len(a) == len(b) and all(same(x, y) for x, y in zip(a, b, strict=True))
    if not hasattr(a, "__dict__"):
        return bool(a == b)
    fields, others = vars(a), vars(b)
    return fields.keys() == others.keys() and all(
        same(value, others[name]) for name, value in fields.items()
    )
