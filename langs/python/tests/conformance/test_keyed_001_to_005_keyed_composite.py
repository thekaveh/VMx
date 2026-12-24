"""Conformance tests: KEYED-001..KEYED-005 — a composite that opens one child per key.

Opening and finding a child, the leave of the previous one, failures, close and other
changes, one call at a time and reconstruct (spec/06 §10, ADR-0452).
"""

from __future__ import annotations

import threading
from collections.abc import Callable
from typing import Any

import pytest

from vmx import (
    ComponentVM,
    CompositeVM,
    ConstructionStatus,
    KeyedCompositeVM,
    KeyedRetention,
    MessageHub,
    RxDispatcher,
)

CONSTRUCTED = ConstructionStatus.CONSTRUCTED
DESTRUCTED = ConstructionStatus.DESTRUCTED
DISPOSED = ConstructionStatus.DISPOSED


class _Page(ComponentVM):
    """A child that records its construct, destruct and dispose hooks."""

    def __init__(self, name: str, scene: _Scene) -> None:
        super().__init__(name=name, hint="", hub=scene.hub, dispatcher=scene.dispatcher)
        self.fails_construct = False
        self.fails_destruct = False
        self._scene = scene

    def _on_construct(self) -> None:
        super()._on_construct()
        self._scene.log.append(f"construct {self.name}")
        if self.fails_construct:
            raise RuntimeError(f"construct {self.name} failed")

    def _on_destruct(self) -> None:
        super()._on_destruct()
        self._scene.log.append(f"destruct {self.name}")
        if self.fails_destruct:
            raise RuntimeError(f"destruct {self.name} failed")

    def _on_dispose(self) -> None:
        super()._on_dispose()
        self._scene.log.append(f"dispose {self.name}")


class _Scene:
    """A Constructed keyed composite, whose hub messages go to a log."""

    def __init__(self, retention: KeyedRetention | None = None) -> None:
        self.hub: MessageHub[Any] = MessageHub()
        self.dispatcher = RxDispatcher.immediate()
        self.log: list[str] = []
        self.created: list[str] = []
        self.pages: KeyedCompositeVM[str, _Page] = (
            KeyedCompositeVM("pages", self.hub, self.dispatcher)
            if retention is None
            else KeyedCompositeVM("pages", self.hub, self.dispatcher, retention=retention)
        )
        self.pages.construct()
        self.hub.messages.subscribe(self._on_message)

    def _on_message(self, message: Any) -> None:
        if message.sender_object is not self.pages:
            return
        name = getattr(message, "action", None) or getattr(message, "property_name", None)
        if name is not None:
            self.log.append(name)

    def page(self, name: str) -> _Page:
        return _Page(name, self)

    def create(self, key: str) -> _Page:
        self.created.append(key)
        return self.page(key)

    def open(self, key: str) -> _Page:
        return self.pages.open(key, self.create)

    def other(self) -> CompositeVM[_Page]:
        return CompositeVM(name="other", hub=self.hub, dispatcher=self.dispatcher)


@pytest.mark.conformance("KEYED-001")
def test_opens_finds_and_selects_one_child_per_key() -> None:
    scene = _Scene(KeyedRetention.RETAIN_ALL)
    pages = scene.pages
    seen: list[_Page | None] = []
    pages.on_collection_changed.subscribe(lambda _: seen.append(pages.get("a")))

    a = scene.open("a")

    assert scene.created == ["a"]
    assert list(pages) == [a]
    assert a.status is CONSTRUCTED
    assert pages.current is a
    assert pages.active_key == "a"
    assert pages.get("a") is a
    assert seen == [a]
    assert pages.get("b") is None

    scene.open("b")
    assert pages.active_key == "b"
    assert scene.open("a") is a
    assert scene.created == ["a", "b"]
    assert pages.current is a
    assert pages.active_key == "a"

    unkeyed = scene.page("u")
    pages.add(unkeyed)
    pages.current = unkeyed
    assert pages.active_key is None

    pages.current = None
    assert pages.active_key is None
    assert [page.name for page in pages] == ["a", "b", "u"]


@pytest.mark.conformance("KEYED-001")
def test_opens_a_key_before_the_construct() -> None:
    scene = _Scene()
    pages: KeyedCompositeVM[str, _Page] = KeyedCompositeVM("idle", scene.hub, scene.dispatcher)

    a = pages.open("a", scene.create)
    assert pages.current is a
    assert a.status is DESTRUCTED

    pages.construct()
    assert pages.current is a
    assert a.status is CONSTRUCTED


@pytest.mark.conformance("KEYED-002")
def test_dispose_inactive_ends_the_previous_child_after_the_switch() -> None:
    scene = _Scene()
    a = scene.open("a")
    scene.log.clear()

    b = scene.open("b")

    assert scene.log == ["construct b", "add", "current", "remove", "destruct a", "dispose a"]
    assert a.status is DISPOSED
    assert list(scene.pages) == [b]
    assert scene.pages.get("a") is None
    assert scene.pages.current is b


@pytest.mark.conformance("KEYED-002")
def test_an_open_ends_only_the_child_that_it_replaces() -> None:
    scene = _Scene()
    pages = scene.pages
    b = scene.open("b")
    pages.current = None
    c = scene.open("c")
    assert b.status is CONSTRUCTED
    assert pages.get("b") is b

    pages.current = b
    assert c.status is CONSTRUCTED
    assert pages.get("c") is c

    scene.created.clear()
    assert scene.open("c") is c
    assert scene.created == []
    assert b.status is DISPOSED
    assert list(pages) == [c]

    def back_to_c(message: Any) -> None:
        if message.sender_object is pages and getattr(message, "property_name", "") == "current":
            subscription.dispose()
            pages.current = c

    subscription = scene.hub.messages.subscribe(back_to_c)
    d = scene.open("d")
    assert pages.current is c
    assert c.status is CONSTRUCTED
    assert pages.active_key == "c"
    assert list(pages) == [c, d]


@pytest.mark.conformance("KEYED-002")
def test_an_open_ends_the_child_that_was_active_before_a_destruct() -> None:
    scene = _Scene()
    pages = scene.pages
    a = scene.open("a")
    pages.destruct()
    b = scene.open("b")
    pages.construct()

    assert a.status is DISPOSED
    assert list(pages) == [b]
    assert pages.get("a") is None
    assert pages.current is b
    assert b.status is CONSTRUCTED


@pytest.mark.conformance("KEYED-002")
def test_retain_all_keeps_the_previous_child() -> None:
    scene = _Scene(KeyedRetention.RETAIN_ALL)
    a = scene.open("a")
    b = scene.open("b")

    assert a.status is CONSTRUCTED
    assert scene.pages.current is b
    assert list(scene.pages) == [a, b]
    assert scene.pages.get("a") is a


@pytest.mark.conformance("KEYED-003")
def test_a_failed_create_or_add_keeps_the_previous_child() -> None:
    scene = _Scene()
    pages = scene.pages
    a = scene.open("a")
    other = scene.other()
    owned = scene.page("owned")
    owned.fails_construct = True
    other.add(owned)
    failing = scene.page("b")
    failing.fails_construct = True

    def refuse(_: str) -> _Page:
        raise RuntimeError("create failed")

    cases: list[tuple[Callable[[str], _Page], str]] = [
        (refuse, "create failed"),
        (lambda _: failing, "construct b failed"),
        (lambda _: a, "already contains"),
        (lambda _: owned, "construct owned failed"),
    ]
    for create, error in cases:
        scene.log.clear()
        with pytest.raises((RuntimeError, ValueError), match=error):
            pages.open("b", create)

        assert list(pages) == [a]
        assert pages.current is a
        assert a.status is CONSTRUCTED
        assert pages.active_key == "a"
        assert pages.get("a") is a
        assert pages.get("b") is None
        assert not {"add", "remove", "current"} & set(scene.log)

    assert failing.status is DISPOSED
    assert failing._parent is None
    assert list(other) == [owned]
    assert owned.status is DESTRUCTED


@pytest.mark.conformance("KEYED-003")
def test_a_failure_of_the_leave_is_raised_after_the_switch() -> None:
    scene = _Scene()
    a = scene.open("a")
    a.fails_destruct = True

    with pytest.raises(RuntimeError, match="destruct a failed"):
        scene.open("b")

    (b,) = scene.pages
    assert scene.pages.current is b
    assert scene.pages.active_key == "b"
    assert scene.pages.get("b") is b
    assert a.status is DISPOSED


@pytest.mark.conformance("KEYED-004")
def test_close_ends_a_child_and_other_leaves_drop_the_key() -> None:
    scene = _Scene(KeyedRetention.RETAIN_ALL)
    pages = scene.pages
    a, b, c, d, e, f = (scene.open(key) for key in "abcdef")
    scene.log.clear()

    assert pages.close("x") is False
    assert pages.close("a") is True
    assert pages.close("f") is True
    assert scene.log == [
        *("remove", "destruct a", "dispose a"),
        *("current", "remove", "destruct f", "dispose f"),
    ]
    assert [a.status, f.status] == [DISPOSED, DISPOSED]
    assert list(pages) == [b, c, d, e]
    assert pages.current is None
    assert pages.active_key is None

    pages.remove(b)
    assert pages.get("b") is None
    pages[0] = scene.page("n")
    assert pages.get("c") is None
    scene.other().add(d)
    assert pages.get("d") is None
    assert pages.get("e") is e
    pages.clear()
    assert pages.get("e") is None
    assert [page.status for page in (b, c, d, e)] == [CONSTRUCTED] * 4

    for page in (b, c, d, e):
        pages.add(page)
    pages.current = d
    assert [pages.get(key) for key in "bcde"] == [None] * 4
    assert pages.active_key is None
    scene.created.clear()
    scene.open("b")
    assert scene.created == ["b"]

    pages.dispose()
    assert pages.get("b") is None
    assert pages.active_key is None
    assert pages.close("b") is False
    late = scene.page("late")
    with pytest.raises(RuntimeError, match="disposing"):
        pages.open("b", lambda _: late)
    assert late.status is DISPOSED


@pytest.mark.conformance("KEYED-005")
def test_one_open_or_close_runs_at_a_time() -> None:
    scene = _Scene(KeyedRetention.RETAIN_ALL)
    pages = scene.pages
    a = scene.open("a")

    def assert_busy() -> None:
        with pytest.raises(RuntimeError, match="already opening or closing"):
            scene.open("d")
        with pytest.raises(RuntimeError, match="already opening or closing"):
            pages.close("a")

    def reentrant(key: str) -> _Page:
        assert_busy()
        return scene.create(key)

    b = pages.open("b", reentrant)
    assert scene.created == ["a", "b"]
    assert pages.get("a") is a
    assert pages.current is b

    creating, proceed = threading.Event(), threading.Event()

    def blocked(key: str) -> _Page:
        creating.set()
        assert proceed.wait(10)
        return scene.create(key)

    opener = threading.Thread(target=pages.open, args=("c", blocked))
    opener.start()
    try:
        assert creating.wait(10)
        assert_busy()
        assert list(pages) == [a, b]
    finally:
        proceed.set()
        opener.join(10)
    assert pages.active_key == "c"
    assert scene.created == ["a", "b", "c"]


@pytest.mark.conformance("KEYED-005")
def test_a_reconstruct_restores_the_active_key() -> None:
    scene = _Scene(KeyedRetention.RETAIN_ALL)
    pages = scene.pages
    a = scene.open("a")
    b = scene.open("b")

    scene.open("a")
    pages.reconstruct()
    assert pages.current is a
    assert pages.active_key == "a"
    assert [a.status, b.status] == [CONSTRUCTED, CONSTRUCTED]

    pages.current = None
    pages.reconstruct()
    assert pages.current is None

    scene.open("a")
    pages.destruct()
    pages.remove(a)
    pages.construct()
    assert pages.current is None
