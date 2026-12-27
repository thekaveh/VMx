"""``_own_member`` checks the member owner under the lock that records it (ADR-0403)."""

from __future__ import annotations

from typing import Any

import pytest

from vmx import ComponentVM, MessageHub, RxDispatcher


def _leaf(name: str) -> ComponentVM:
    return ComponentVM(name=name, hub=MessageHub(), dispatcher=RxDispatcher.immediate())


class _RunFirst:
    """A lock that runs ``action`` once, before its first acquisition."""

    def __init__(self, inner: Any, action: Any) -> None:
        self._inner = inner
        self._action = action

    def __enter__(self) -> Any:
        action, self._action = self._action, None
        if action is not None:
            action()
        return self._inner.__enter__()

    def __exit__(self, *exc: Any) -> Any:
        return self._inner.__exit__(*exc)


def test_a_registration_that_lost_the_race_to_another_owner_is_refused() -> None:
    member, first, second = _leaf("member"), _leaf("first"), _leaf("second")
    second._lifecycle_lock = _RunFirst(  # type: ignore[assignment]
        second._lifecycle_lock, lambda: first._own_member(member)
    )

    with pytest.raises(ValueError, match="already has an owner"):
        second._own_member(member)

    assert member._member_owner is first
    assert member not in second._owned_members


def test_a_concurrent_repeat_by_one_owner_keeps_one_registration() -> None:
    member, owner = _leaf("member"), _leaf("owner")
    owner._lifecycle_lock = _RunFirst(  # type: ignore[assignment]
        owner._lifecycle_lock, lambda: owner._own_member(member)
    )

    assert owner._own_member(member) is member

    assert owner._owned_members == [member]
