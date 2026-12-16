"""Deprecated constructor keywords that keep working until removal (ADR-0325, #1593)."""

from __future__ import annotations

import warnings
from typing import Final, TypeVar, final

T = TypeVar("T")


@final
class _Unset:
    """The type of :data:`UNSET`: a keyword the caller did not pass."""

    __slots__ = ()

    def __repr__(self) -> str:
        return "UNSET"


UNSET: Final = _Unset()


def resolve_required(
    owner: str, new_name: str, new: T | _Unset, old_name: str, old: T | _Unset
) -> T:
    """Return the value of a required keyword that has a deprecated old name."""
    if isinstance(old, _Unset):
        if isinstance(new, _Unset):
            raise TypeError(f"{owner}() missing required keyword argument: '{new_name}'")
        return new
    if not isinstance(new, _Unset):
        raise TypeError(f"{owner}() got both '{new_name}' and its deprecated alias '{old_name}'")
    _warn(owner, new_name, old_name)
    return old


def resolve_optional(
    owner: str, new_name: str, new: T | None, old_name: str, old: T | None
) -> T | None:
    """Return the value of an optional keyword that has a deprecated old name."""
    if old is None:
        return new
    if new is not None:
        raise TypeError(f"{owner}() got both '{new_name}' and its deprecated alias '{old_name}'")
    _warn(owner, new_name, old_name)
    return old


def _warn(owner: str, new_name: str, old_name: str) -> None:
    warnings.warn(
        f"{owner}(): '{old_name}' is deprecated; use '{new_name}' (#1593).",
        DeprecationWarning,
        stacklevel=4,
    )
