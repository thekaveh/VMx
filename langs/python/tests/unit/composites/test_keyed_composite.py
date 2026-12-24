"""The cases of ``KeyedCompositeVM`` that no conformance ID covers (spec/06 §10, ADR-0452)."""

from __future__ import annotations

import sys
import threading
from collections.abc import Callable
from contextlib import suppress
from typing import Any, NoReturn

import pytest

from vmx import (
    ComponentVM,
    CompositeVM,
    ConstructionStatus,
    FilteredCompositeVM,
    KeyedCompositeVM,
    KeyedRetention,
    MessageHub,
    RxDispatcher,
    reconcile,
)
from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.components.base import ComponentVMBase

DISPOSED = ConstructionStatus.DISPOSED
CONSTRUCTED = ConstructionStatus.CONSTRUCTED

Pages = KeyedCompositeVM[str, ComponentVMBase]


class _Services:
    def __init__(self) -> None:
        self.hub: MessageHub[Any] = MessageHub()
        self.dispatcher = RxDispatcher.immediate()

    def page(self, name: str, on_destruct: Callable[[], None] | None = None) -> ComponentVM:
        return ComponentVM(
            name=name, hub=self.hub, dispatcher=self.dispatcher, on_destruct=on_destruct
        )

    def pages(self, retention: KeyedRetention = KeyedRetention.DISPOSE_INACTIVE) -> Pages:
        pages: Pages = KeyedCompositeVM("pages", self.hub, self.dispatcher, retention=retention)
        pages.construct()
        return pages

    def composite(self) -> CompositeVM[ComponentVMBase]:
        return CompositeVM(name="other", hub=self.hub, dispatcher=self.dispatcher)

    def at_next_current(self, pages: Pages, action: Callable[[], object]) -> None:
        """Run *action* once, at the next ``current`` message of *pages*."""

        def on_message(message: Any) -> None:
            if (
                message.sender_object is pages
                and getattr(message, "property_name", "") == "current"
            ):
                subscription.dispose()
                action()

        subscription = self.hub.messages.subscribe(on_message)


@pytest.fixture
def services() -> _Services:
    return _Services()


def _boom(*_: object) -> NoReturn:
    raise RuntimeError("subscriber failed")


def _dawdle(_: object) -> None:
    """Keep the membership transaction of a change open for a while."""
    sum(range(200))


def test_an_unknown_retention_is_refused(services: _Services) -> None:
    with pytest.raises(ValueError, match="keep_some"):
        services.pages("keep_some")  # type: ignore[arg-type]


def test_a_failing_subscriber_does_not_stop_the_switch(services: _Services) -> None:
    pages = services.pages()
    a = pages.open("a", services.page)
    pages.on_collection_changed.subscribe(_boom)

    with pytest.raises(RuntimeError, match="subscriber failed"):
        pages.open("b", services.page)

    b = pages.get("b")
    assert b is not None
    assert list(pages) == [b]
    assert pages.current is b
    assert a.status is DISPOSED
    with pytest.raises(RuntimeError, match="subscriber failed"):
        pages.close("b")
    assert b.status is DISPOSED
    assert list(pages) == []


def test_itself_and_a_missing_child_are_refused_and_not_disposed(services: _Services) -> None:
    pages = services.pages()
    a = pages.open("a", services.page)
    with pytest.raises(ValueError, match="parent cycle"):
        pages.open("b", lambda _: pages)
    with pytest.raises(ValueError, match="must not be None"):
        pages.open("b", lambda _: None)  # type: ignore[arg-type, return-value]
    assert pages.status is CONSTRUCTED
    assert pages.current is a


def test_a_disposed_candidate_leaves_again(services: _Services) -> None:
    pages: Pages = KeyedCompositeVM("idle", services.hub, services.dispatcher)
    a = pages.open("a", services.page)
    dead = services.page("dead")
    dead.dispose()

    with pytest.raises(ValueError, match="not a member"):
        pages.open("b", lambda _: dead)

    assert list(pages) == [a]
    assert pages.current is a
    assert pages.get("b") is None


def test_a_child_that_disposed_itself_keeps_its_key_until_close(services: _Services) -> None:
    pages = services.pages()
    a = pages.open("a", services.page)
    a.dispose()

    assert pages.active_key is None
    with pytest.raises(ValueError, match="not a member"):
        pages.open("a", services.page)
    assert pages.close("a") is True
    assert pages.open("a", services.page) is not a


def test_the_batch_of_the_caller_closes_after_the_leave(services: _Services) -> None:
    pages = services.pages()
    a = pages.open("a", services.page)
    events: list[tuple[str, bool]] = []
    pages.on_collection_changed.subscribe(
        lambda event: events.append((event.action, a.status is DISPOSED))
    )

    with pages.batch_update():
        pages.open("b", services.page)
        assert events == []

    assert events == [("reset", True)]


def test_a_previous_child_with_a_new_owner_is_not_disposed(services: _Services) -> None:
    pages = services.pages()
    other = services.composite()
    a = pages.open("a", services.page)
    pages.on_collection_changed.subscribe(
        lambda event: other.add(a) if event.action == "remove" else None
    )

    pages.open("b", services.page)

    assert list(other) == [a]
    assert a.status is CONSTRUCTED


def test_other_changes_keep_or_drop_the_keys(services: _Services) -> None:
    pages = services.pages(KeyedRetention.RETAIN_ALL)
    a = pages.open("a", services.page)
    b = pages.open("b", services.page)
    pages.move(0, 1)
    closed = services.composite()
    closed.dispose()
    with pytest.raises(RuntimeError, match="disposing"):
        closed.add(b)
    assert [pages.get("a"), pages.get("b"), pages.active_key] == [a, b, "b"]

    reconcile(
        pages,
        ["b", "c"],
        item_key=lambda key: key,
        child_key=lambda child: child.name,
        create=services.page,
    )

    assert [child.name for child in pages] == ["b", "c"]
    assert [pages.get("a"), pages.get("b"), pages.get("c")] == [None, b, None]
    assert a.status is DISPOSED

    del pages[0]
    assert pages.get("b") is None
    assert b.status is CONSTRUCTED


def test_a_filtered_view_reads_it_as_any_composite(services: _Services) -> None:
    pages = services.pages(KeyedRetention.RETAIN_ALL)
    view = FilteredCompositeVM(pages, predicate=lambda child: child.name != "a")
    pages.open("a", services.page)
    pages.open("b", services.page)
    assert [child.name for child in view.visible] == ["b"]


def test_a_disposal_during_the_open_disposes_the_candidate(services: _Services) -> None:
    pages = services.pages()
    late = services.page("late")
    a = pages.open("a", services.page)

    def dispose_first(_: str) -> ComponentVM:
        pages.dispose()
        return late

    with pytest.raises(RuntimeError, match="disposing"):
        pages.open("b", dispose_first)
    assert [a.status, late.status, pages.status] == [DISPOSED] * 3

    kept = services.pages()
    kept.on_collection_changed.subscribe(lambda _: kept.dispose())
    added = services.page("added")
    with pytest.raises(RuntimeError, match="disposing"):
        kept.open("b", lambda _: added)
    assert [added.status, kept.status] == [DISPOSED] * 2


def test_a_selection_made_while_destructed_wins(services: _Services) -> None:
    pages = services.pages(KeyedRetention.RETAIN_ALL)
    pages.open("a", services.page)
    pages.destruct()
    b = pages.open("b", services.page)

    pages.construct()

    assert pages.current is b
    assert b.status is CONSTRUCTED


def test_a_child_that_disposed_itself_is_no_longer_active(services: _Services) -> None:
    pages = services.pages()
    a = pages.open("a", services.page)
    a.dispose()
    pages.reconstruct()
    assert pages.current is None

    b = pages.open("b", services.page)

    assert list(pages) == [a, b]
    assert pages.get("a") is a


def test_a_child_that_disposed_itself_while_destructed_leaves_at_the_next_open(
    services: _Services,
) -> None:
    pages = services.pages()
    a = pages.open("a", services.page)
    pages.destruct()
    a.dispose()

    b = pages.open("b", services.page)

    assert list(pages) == [b]
    assert pages.get("a") is None


def test_a_current_child_without_a_key_is_not_ended(services: _Services) -> None:
    pages = services.pages()
    a = pages.open("a", services.page)
    unkeyed = services.page("u")
    pages.add(unkeyed)
    pages.current = unkeyed

    b = pages.open("b", services.page)

    assert pages.current is b
    assert unkeyed.status is CONSTRUCTED
    assert list(pages) == [a, unkeyed, b]


def test_the_previous_child_ends_when_a_handler_selects_a_third_one(services: _Services) -> None:
    pages = services.pages()
    c = pages.open("c", services.page)
    pages.current = None
    a = pages.open("a", services.page)
    services.at_next_current(pages, lambda: setattr(pages, "current", c))

    b = pages.open("b", services.page)

    assert pages.current is c
    assert pages.get("b") is b
    assert b.status is CONSTRUCTED
    assert a.status is DISPOSED
    assert list(pages) == [c, b]


def test_another_child_that_a_callback_adds_gets_no_key(services: _Services) -> None:
    pages = services.pages(KeyedRetention.RETAIN_ALL)
    x, y = services.page("x"), services.page("y")
    services.at_next_current(pages, lambda: pages.add(y))

    def create(name: str) -> ComponentVM:
        pages.add(x)
        return services.page(name)

    b = pages.open("b", create)

    assert list(pages) == [x, b, y]
    assert pages.get("b") is b
    for child in (x, y):
        pages.current = child
        assert pages.active_key is None


def test_a_child_that_a_failed_candidate_adds_gets_no_key(services: _Services) -> None:
    pages = services.pages(KeyedRetention.RETAIN_ALL)
    z = services.page("z")

    class Failing(ComponentVM):
        def _on_construct(self) -> None:
            _boom()

        def _on_dispose(self) -> None:
            pages.add(z)

    with pytest.raises(RuntimeError, match="subscriber failed"):
        pages.open(
            "b",
            lambda name: Failing(name=name, hub=services.hub, dispatcher=services.dispatcher),
        )

    assert list(pages) == [z]
    assert pages.get("b") is None


def test_only_the_add_of_the_open_gives_the_key(services: _Services) -> None:
    pages = services.pages(KeyedRetention.RETAIN_ALL)

    def add_again() -> None:
        child = pages.current
        assert child is not None
        pages.remove(child)
        pages.add(child)
        pages.current = child

    services.at_next_current(pages, add_again)
    b = pages.open("b", services.page)
    assert list(pages) == [b]
    assert pages.get("b") is None

    a = pages.open("a", services.page)
    pages.current = b
    assert pages.active_key is None
    services.at_next_current(pages, add_again)
    assert pages.open("a", services.page) is a
    assert list(pages) == [b, a]
    assert pages.get("a") is None
    assert pages.current is a


def test_a_switch_that_a_callback_made_completes_and_the_first_failure_is_raised(
    services: _Services,
) -> None:
    pages = services.pages()
    a = pages.open("a", lambda name: services.page(name, on_destruct=_boom))

    def select_and_dispose(event: CollectionChangedEvent) -> None:
        if event.action == "add":
            child = pages.get("b")
            assert child is not None
            pages.current = child
            child.dispose()

    pages.on_collection_changed.subscribe(select_and_dispose)

    # The refusal of the setter comes before the failure of the leave.
    with pytest.raises(ValueError, match="not a member"):
        pages.open("b", services.page)

    assert a.status is DISPOSED
    assert pages.current is None
    assert [child.name for child in pages] == ["b"]


def test_a_current_child_without_a_key_is_not_remembered(services: _Services) -> None:
    pages = services.pages(KeyedRetention.RETAIN_ALL)
    pages.open("a", services.page)
    unkeyed = services.page("u")
    pages.add(unkeyed)
    pages.current = unkeyed

    pages.reconstruct()

    assert pages.current is None


def test_an_open_while_destructing_changes_no_selection(services: _Services) -> None:
    pages = services.pages()
    opened: list[ComponentVMBase] = []

    def open_b() -> None:
        if not opened:
            opened.append(pages.open("b", services.page))

    a = pages.open("a", lambda name: services.page(name, on_destruct=open_b))

    pages.destruct()
    assert list(pages) == [a, *opened]
    assert pages.current is None

    pages.construct()
    assert pages.current is a
    assert pages.get("b") is opened[0]


class _LateRemoval(KeyedCompositeVM[str, ComponentVMBase]):
    """Another thread's removal of a child is always just ahead of the own ``remove``."""

    foreign: ComponentVMBase | None = None

    def remove(self, item: ComponentVMBase) -> bool:
        foreign, self.foreign = self.foreign, None
        if foreign is not item:
            return super().remove(item)
        removed, proceed = threading.Event(), threading.Event()

        def hold(_: object) -> None:
            removed.set()
            assert proceed.wait(10)

        subscription = self.on_collection_changed.subscribe(hold)
        remover = threading.Thread(target=super().remove, args=(item,))
        remover.start()
        try:
            assert removed.wait(10)
            return super().remove(item)
        finally:
            subscription.dispose()
            proceed.set()
            remover.join(10)


@pytest.mark.parametrize("call", ["open", "close"])
def test_a_child_that_another_thread_removes_stays_alive(services: _Services, call: str) -> None:
    """The container's own removal raises then, but it has not taken the child out (rule 7)."""
    pages = _LateRemoval("pages", services.hub, services.dispatcher)
    pages.construct()
    a = pages.open("a", services.page)
    pages.foreign = a

    with pytest.raises(RuntimeError, match="already in progress"):
        if call == "open":
            pages.open("b", services.page)
        else:
            pages.close("a")

    assert a not in pages
    assert pages.get("a") is None
    assert a.status is CONSTRUCTED


class _LostKey(KeyedCompositeVM[str, ComponentVMBase]):
    """Another thread takes the key of ``victim``, once, after a call found it by the key."""

    victim: ComponentVMBase | None = None

    def _take_the_key(self) -> None:
        victim, self.victim = self.victim, None
        if victim is None:
            return
        thread = threading.Thread(target=lambda: super(_LostKey, self).remove(victim))
        thread.start()
        thread.join(10)
        assert victim not in self
        thread = threading.Thread(target=self.add, args=(victim,))
        thread.start()
        thread.join(10)

    def remove(self, item: ComponentVMBase) -> bool:
        self._take_the_key()
        return super().remove(item)

    def _set_current(self, value: ComponentVMBase | None, **options: Any) -> None:
        if self.victim is value:
            self._take_the_key()
        super()._set_current(value, **options)


def test_close_ends_no_child_that_lost_its_key_after_the_lookup(services: _Services) -> None:
    pages = _LostKey("pages", services.hub, services.dispatcher)
    pages.construct()
    a = pages.victim = pages.open("a", services.page)

    assert pages.close("a") is False

    assert list(pages) == [a]
    assert a.status is CONSTRUCTED
    assert pages.get("a") is None


def test_open_ends_no_previous_child_that_lost_its_key(services: _Services) -> None:
    pages = _LostKey("pages", services.hub, services.dispatcher)
    pages.construct()
    a = pages.victim = pages.open("a", services.page)

    b = pages.open("b", services.page)

    assert list(pages) == [b, a]
    assert a.status is CONSTRUCTED
    assert pages.current is b


def test_open_creates_a_child_when_the_found_one_lost_its_key(services: _Services) -> None:
    pages = _LostKey("pages", services.hub, services.dispatcher)
    pages.construct()
    a = pages.open("a", services.page)
    pages.current = None
    pages.victim = a
    selected: list[ComponentVMBase | None] = []
    services.at_next_current(pages, lambda: selected.append(pages.current))

    opened = pages.open("a", services.page)

    assert selected == [opened], "the child without the key was never current"
    assert opened is not a
    assert list(pages) == [a, opened]
    assert pages.get("a") is opened
    assert pages.current is opened
    assert a.status is CONSTRUCTED


def test_a_child_that_another_thread_removed_stays_alive_under_contention(
    services: _Services,
) -> None:
    switch_interval = sys.getswitchinterval()
    sys.setswitchinterval(1e-6)
    try:
        for round_ in range(300):
            pages = services.pages()
            a = pages.open("a", services.page)
            pages.on_collection_changed.subscribe(_dawdle)
            start = threading.Barrier(2)
            removed: list[bool] = []

            def remove(
                pages: Pages = pages,
                a: ComponentVMBase = a,
                start: threading.Barrier = start,
                removed: list[bool] = removed,
                round_: int = round_,
            ) -> None:
                start.wait(10)
                with suppress(RuntimeError):
                    removed.append(pages.remove(a))
                    if removed == [True] and round_ % 2 == 0:
                        pages.add(a)

            remover = threading.Thread(target=remove)
            remover.start()
            start.wait(10)
            with suppress(RuntimeError):
                pages.close("a")
            remover.join(10)

            if removed == [True]:
                assert a.status is CONSTRUCTED
    finally:
        sys.setswitchinterval(switch_interval)


def test_the_keys_follow_the_members_under_contention(services: _Services) -> None:
    pages = services.pages()

    def work(seed: int) -> None:
        for step in range(200):
            key = str((seed + step) % 5)
            try:
                if step % 3:
                    pages.open(key, services.page)
                else:
                    pages.close(key)
                current = pages.current
                if step % 7 == 0 and current is not None:
                    pages.remove(current)
            except (RuntimeError, ValueError):
                # A concurrent call or change was refused.
                continue

    threads = [threading.Thread(target=work, args=(seed,)) for seed in range(4)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join(60)

    members = list(pages)
    keyed = {key: pages.get(key) for key in map(str, range(5))}
    assert all(child is None or child in members for child in keyed.values())
    assert all(child is None or child.name == key for key, child in keyed.items())
    assert all(child.status is CONSTRUCTED for child in members)
    pages.close("0")  # no call is left running
