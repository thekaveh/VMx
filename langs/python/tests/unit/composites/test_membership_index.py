"""Container membership answers come from an identity index (#2503).

The index mirrors the ordered child list through every mutation path. Each
step checks the public membership answers against the list: a member is
found and refuses a second add, a child that left is not found and can be
added again, and Current takes a member and refuses a stranger.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable
from typing import Any

import pytest

from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.composites.builders import CompositeVMBuilder
from vmx.forwarding.component import ForwardingComponentVM
from vmx.groups.builders import GroupVMBuilder
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub

_KINDS = ("composite", "group")


def _child(name: str, on_construct: Callable[[], None] | None = None) -> ComponentVM:
    builder = ComponentVMBuilder().name(name).services(MessageHub(), RxDispatcher.immediate())
    if on_construct is not None:
        builder = builder.on_construct(on_construct)
    return builder.build()


def _flaky(name: str) -> ComponentVM:
    """A child whose first construct fails, so an add that constructs it rolls back."""
    failures = [True]

    def on_construct() -> None:
        if failures[0]:
            failures[0] = False
            raise RuntimeError("boom")

    return _child(name, on_construct)


def _container(
    kind: str,
    *,
    children: Callable[[], Iterable[ComponentVM]] | None = None,
    auto_construct: bool = False,
) -> Any:
    builder: Any = CompositeVMBuilder() if kind == "composite" else GroupVMBuilder()
    builder = builder.name(kind).services(MessageHub(), RxDispatcher.immediate())
    builder = builder.children(children or (lambda: ()))
    if auto_construct:
        builder = builder.auto_construct_on_add(True)
    return builder.build()


def _assert_members(
    container: Any,
    kind: str,
    members: list[ComponentVM],
    universe: tuple[ComponentVM, ...],
) -> None:
    """Each public membership answer must agree with the ordered list."""
    assert list(container) == members
    assert len(container) == len(members)
    for position, member in enumerate(members):
        assert member in container
        assert container.index_of(member) == position
        # A member is a duplicate: adding it again is refused and changes nothing.
        with pytest.raises(ValueError, match="already contains"):
            container.add(member)
    for stranger in universe:
        if any(stranger is member for member in members):
            continue
        assert stranger not in container
        assert container.index_of(stranger) == -1
        assert container.remove(stranger) is False
        if kind == "composite":
            with pytest.raises(ValueError, match="not a member"):
                container.current = stranger
    assert list(container) == members
    if kind == "composite" and members:
        container.current = members[-1]
        assert container.current is members[-1]


@pytest.mark.parametrize("kind", _KINDS)
def test_index_follows_every_mutation(kind: str) -> None:
    a, b, c, d, e = (_child(name) for name in "abcde")
    flaky_add, flaky_insert, flaky_replace = _flaky("fa"), _flaky("fi"), _flaky("fr")
    p, q, r = _child("p"), _child("q"), _child("r")
    universe = (a, b, c, d, e, flaky_add, flaky_insert, flaky_replace, p, q, r)

    # Constructed, so each add constructs its child (auto-construct on add).
    container = _container(kind, auto_construct=True)
    container.construct()

    container.add(a)
    container.add(b)
    _assert_members(container, kind, [a, b], universe)

    container.insert(0, c)
    _assert_members(container, kind, [c, a, b], universe)

    container[1] = d  # replaces a, which leaves
    _assert_members(container, kind, [c, d, b], universe)

    assert container.remove(c) is True
    _assert_members(container, kind, [d, b], universe)

    container.remove_at(0)  # removes d
    _assert_members(container, kind, [b], universe)

    for child in (a, c, d):
        container.add(child)
    container.move(0, 2)
    _assert_members(container, kind, [a, c, b, d], universe)

    # Transfer out: adding a member to another container takes it from this one.
    other = _container(kind)
    other.add(a)
    _assert_members(container, kind, [c, b, d], universe)
    _assert_members(other, kind, [a], universe)
    container.add(a)
    _assert_members(container, kind, [c, b, d, a], universe)
    _assert_members(other, kind, [], universe)

    # Failed adds roll back: the child is not a member, and a retry succeeds.
    with pytest.raises(RuntimeError, match="boom"):
        container.add(flaky_add)
    _assert_members(container, kind, [c, b, d, a], universe)
    container.add(flaky_add)
    _assert_members(container, kind, [c, b, d, a, flaky_add], universe)

    with pytest.raises(RuntimeError, match="boom"):
        container.insert(0, flaky_insert)
    _assert_members(container, kind, [c, b, d, a, flaky_add], universe)
    container.insert(0, flaky_insert)
    _assert_members(container, kind, [flaky_insert, c, b, d, a, flaky_add], universe)

    # A failed replacement restores the replaced child at its index.
    with pytest.raises(RuntimeError, match="boom"):
        container[0] = flaky_replace
    _assert_members(container, kind, [flaky_insert, c, b, d, a, flaky_add], universe)
    container[0] = flaky_replace
    _assert_members(container, kind, [flaky_replace, c, b, d, a, flaky_add], universe)

    container.clear()
    _assert_members(container, kind, [], universe)

    # Factory population: the children it attaches are members.
    populated = _container(kind, children=lambda: [p, q, r])
    populated.construct()
    _assert_members(populated, kind, [p, q, r], universe)


@pytest.mark.parametrize("kind", _KINDS)
def test_alias_is_a_member_by_its_wrapped_identity(kind: str) -> None:
    wrapped = _child("wrapped")
    alias: Any = ForwardingComponentVM(wrapped)  # type: ignore[arg-type]
    container = _container(kind)

    container.add(alias)
    assert alias in container
    # The duplicate check compares ownership identities: the wrapped child is a member too.
    with pytest.raises(ValueError, match="already contains"):
        container.add(wrapped)

    assert container.remove(alias) is True
    assert alias not in container
    container.add(wrapped)  # free again once the alias has left
    assert list(container) == [wrapped]
