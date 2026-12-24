"""Edge cases of ``reconcile`` beside COMP-067..COMP-069 (spec/06 §4.5, ADR-0451)."""

from __future__ import annotations

import threading
from collections.abc import Callable, Iterable, Iterator
from itertools import permutations
from typing import Any

import pytest

from vmx import (
    ComponentVM,
    CompositeVM,
    ConstructionStatus,
    ForwardingCompositeVM,
    GroupVM,
    MessageHub,
    RxDispatcher,
    VmCollectionProto,
    reconcile,
)

SERVICES: dict[str, Any] = {"hub": MessageHub(), "dispatcher": RxDispatcher.immediate()}


def _row(key: str) -> ComponentVM:
    return ComponentVM(name=key, hint="", **SERVICES)


def _composite(keys: str, **options: Any) -> CompositeVM[ComponentVM]:
    composite = CompositeVM[ComponentVM](name="rows", hint="", **SERVICES, **options)
    for key in keys:
        composite.add(_row(key))
    composite.construct()
    return composite


def _group(keys: str) -> GroupVM[ComponentVM]:
    group = GroupVM[ComponentVM](name="rows", hint="", **SERVICES)
    for key in keys:
        group.add(_row(key))
    group.construct()
    return group


def _actions(collection: VmCollectionProto[ComponentVM]) -> list[str]:
    actions: list[str] = []
    collection.on_collection_changed.subscribe(lambda event: actions.append(event.action))  # type: ignore[attr-defined]
    return actions


def _apply(
    collection: VmCollectionProto[ComponentVM],
    keys: Iterable[str],
    *,
    create: Callable[[str], ComponentVM] = _row,
    update: Callable[[ComponentVM, str], None] | None = None,
) -> None:
    reconcile(
        collection,
        keys,
        item_key=lambda key: key,
        child_key=lambda row: row.name,
        create=create,
        update=update,
    )


def _names(collection: Iterable[ComponentVM]) -> str:
    return "".join(row.name for row in collection)


@pytest.mark.parametrize("make", [_composite, _group])
def test_every_snapshot_of_four_keys_gives_its_order_and_keeps_the_children(
    make: Callable[[str], CompositeVM[ComponentVM] | GroupVM[ComponentVM]],
) -> None:
    for size in range(6):
        for wanted in permutations("abcxy", size):
            collection = make("abc")
            before = {row.name: row for row in collection}
            actions = _actions(collection)

            _apply(collection, wanted)

            assert _names(collection) == "".join(wanted)
            for row in collection:
                assert before.get(row.name, row) is row
            for name, row in before.items():
                gone = row.status is ConstructionStatus.DISPOSED
                assert gone is (name not in wanted), f"{name} for {wanted}"
            assert actions == ([] if wanted == ("a", "b", "c") else ["reset"])


def test_the_items_and_every_key_are_read_once() -> None:
    composite = _composite("ab")
    reads: list[str] = []

    def items() -> Iterator[str]:
        for key in "bc":
            reads.append(f"read {key}")
            yield key

    def key_of(prefix: str, key: str) -> str:
        reads.append(f"{prefix} {key}")
        return key

    reconcile(
        composite,
        items(),
        item_key=lambda key: key_of("item", key),
        child_key=lambda row: key_of("child", row.name),
        create=_row,
    )

    assert reads == ["read b", "read c", "item b", "item c", "child a", "child b"]


def test_a_failing_key_function_changes_nothing() -> None:
    composite = _composite("ab")
    actions = _actions(composite)

    def item_key(_item: str) -> str:
        raise LookupError("no key")

    with pytest.raises(LookupError):
        reconcile(composite, "b", item_key=item_key, child_key=lambda row: row.name, create=_row)

    assert (_names(composite), actions) == ("ab", [])


def test_a_key_function_that_changes_the_collection_stops_the_call_first() -> None:
    composite = _composite("ab")
    actions = _actions(composite)

    def child_key(row: ComponentVM) -> str:
        if row.name == "a":
            composite.move(0, 1)
        return row.name

    with pytest.raises(RuntimeError):
        reconcile(composite, "", item_key=str, child_key=child_key, create=_row)

    assert (_names(composite), actions) == ("ba", ["move"])


def test_a_key_that_update_changes_counts_in_the_next_reconcile() -> None:
    composite = _composite("ab")
    a = composite[0]
    keys: dict[str, str] = {}

    def update(row: ComponentVM, key: str) -> None:
        keys[row.name] = f"new {key}"

    def apply(wanted: list[str]) -> None:
        reconcile(
            composite,
            wanted,
            item_key=lambda key: key,
            child_key=lambda row: keys.get(row.name, row.name),
            create=_row,
            update=update,
        )

    apply(["a", "b"])
    assert composite[0] is a

    keys["b"] = "b"
    apply(["b", "new a"])
    assert composite[1] is a
    assert _names(composite) == "ba"


def test_a_callback_that_replaces_a_placed_child_is_found_at_the_end() -> None:
    composite = _composite("ab")

    def update(row: ComponentVM, _key: str) -> None:
        if row.name == "b":
            composite[0] = _row("z")

    with pytest.raises(RuntimeError):
        _apply(composite, "ab", update=update)

    assert _names(composite) == "zb"


def test_a_callback_that_disposes_the_collection_stops_the_call() -> None:
    composite = _composite("abc")
    removed = composite[0]
    created: list[str] = []

    def create(key: str) -> ComponentVM:
        created.append(key)
        return _row(key)

    with pytest.raises(RuntimeError, match="disposed"):
        _apply(composite, "bxc", create=create, update=lambda _row, _key: composite.dispose())

    assert created == []
    assert removed.status is ConstructionStatus.DISPOSED


def test_a_reset_subscriber_can_dispose_the_collection_but_not_reconcile_it() -> None:
    composite = _composite("abc")
    refused: list[str] = []

    def on_change(_event: object) -> None:
        with pytest.raises(RuntimeError) as failure:
            _apply(composite, "a")
        refused.append(str(failure.value))
        composite.dispose()

    composite.on_collection_changed.subscribe(on_change)

    _apply(composite, "cb")

    assert refused == ["reconcile: this collection is already being reconciled"]
    assert composite.status is ConstructionStatus.DISPOSED


def test_a_removal_that_raises_after_its_commit_still_disposes_the_child() -> None:
    def on_current_changed(current: ComponentVM | None) -> None:
        if current is None:
            raise LookupError("current callback")

    composite = _composite("abc", on_current_changed=on_current_changed)
    a, b = composite[0], composite[1]
    composite.current = a

    with pytest.raises(LookupError):
        _apply(composite, "c")

    assert _names(composite) == "bc"
    assert a.status is ConstructionStatus.DISPOSED
    assert b.status is ConstructionStatus.CONSTRUCTED


def test_the_first_failure_wins_over_a_failing_reset_subscriber() -> None:
    composite = _composite("ab")
    a = composite[0]

    def on_change(_event: object) -> None:
        raise LookupError("subscriber")

    composite.on_collection_changed.subscribe(on_change)

    def update(_row: ComponentVM, _key: str) -> None:
        raise ArithmeticError("update")

    with pytest.raises(ArithmeticError):
        _apply(composite, "b", update=update)
    assert a.status is ConstructionStatus.DISPOSED
    with pytest.raises(LookupError):
        _apply(composite, "bx")


def test_a_child_of_another_container_moves_over() -> None:
    composite, other = _composite("ab"), _group("xy")
    x = other[0]

    _apply(composite, "bx", create=lambda _key: x)

    assert (_names(composite), _names(other)) == ("bx", "y")
    assert composite[1] is x


def test_a_removed_child_that_a_callback_gave_an_owner_is_not_disposed() -> None:
    composite, other, owner = _composite("abc"), _group(""), _row("owner")
    a, b = composite[0], composite[1]

    def adopt(_row: ComponentVM, _key: str) -> None:
        other.add(a)
        owner._own_member(b)

    _apply(composite, "c", update=adopt)

    assert a.status is ConstructionStatus.CONSTRUCTED
    assert b.status is ConstructionStatus.CONSTRUCTED


def test_an_outer_batch_publishes_the_reset_when_it_closes() -> None:
    composite = _composite("abc")
    a = composite[0]
    actions = _actions(composite)

    with composite.batch_update():
        _apply(composite, "cb")
        assert actions == []
        assert a.status is ConstructionStatus.DISPOSED

    assert actions == ["reset"]


def test_a_decorator_and_its_composite_are_one_collection() -> None:
    composite = _composite("ab")
    decorator = ForwardingCompositeVM[ComponentVM](composite)
    refusals: list[bool] = []

    def update(_row: ComponentVM, _key: str) -> None:
        with pytest.raises(RuntimeError, match="already"):
            _apply(composite, "")
        refusals.append(True)

    _apply(decorator, "ba", update=update)

    assert refusals == [True, True]
    assert _names(composite) == "ba"


def test_another_thread_is_refused_while_a_reconcile_runs() -> None:
    composite = _composite("ab")
    failures: list[BaseException] = []

    def foreign() -> None:
        try:
            _apply(composite, "")
        except RuntimeError as error:
            failures.append(error)

    def update(_row: ComponentVM, _key: str) -> None:
        thread = threading.Thread(target=foreign)
        thread.start()
        thread.join()

    _apply(composite, "a", update=update)

    assert len(failures) == 1
    assert _names(composite) == "a"
    _apply(composite, "")
    assert _names(composite) == ""
