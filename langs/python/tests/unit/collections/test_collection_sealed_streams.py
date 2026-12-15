"""Observable collections expose sealed streams and read-only key views, and complete on dispose."""

from __future__ import annotations

from reactivex.subject import Subject

from vmx.collections.observable_dictionary import ObservableDictionary
from vmx.collections.observable_list import ObservableList


def _assert_sealed(observable: object) -> None:
    """A sealed observable exposes neither ``on_next`` nor ``dispose``."""
    assert not isinstance(observable, Subject)
    assert not hasattr(observable, "on_next")
    assert not hasattr(observable, "on_completed")
    assert not hasattr(observable, "dispose")


def test_vmx_013_observable_list_streams_are_sealed() -> None:
    lst: ObservableList[int] = ObservableList()
    _assert_sealed(lst.on_item_added)
    assert lst.on_item_added is not lst._added_subject

    received: list[tuple[int, int]] = []
    lst.on_item_added.subscribe(on_next=received.append)
    lst.add(7)
    assert received == [(7, 0)]


def test_vmx_014_key_views_are_read_only_but_observable() -> None:
    d: ObservableDictionary[str, int, str] = ObservableDictionary()

    keys1 = d.keys1
    # No mutators leaked.
    for mutator in ("add", "append", "insert", "remove", "remove_at", "clear", "replace"):
        assert not hasattr(keys1, mutator), f"keys1 must not expose {mutator!r}"

    # Granular observable still works and the view reflects the live axis.
    added: list[str] = []
    d.keys1.on_item_added.subscribe(on_next=lambda e: added.append(e[0]))
    d.add("a", 1, "v1")
    d.add("a", 2, "v2")  # same key1 -> no new keys1 entry
    d.add("b", 3, "v3")
    assert added == ["a", "b"]
    assert list(d.keys1) == ["a", "b"]
    assert d.keys1.count == 2


def test_vmx_096_observable_list_dispose_completes_subjects() -> None:
    lst: ObservableList[int] = ObservableList()
    completed: list[bool] = []
    lst.on_reset.subscribe(on_completed=lambda: completed.append(True))

    lst.dispose()
    assert completed == [True]
    lst.dispose()  # idempotent


def test_vmx_096_observable_dictionary_dispose_completes_subjects() -> None:
    d: ObservableDictionary[str, int, str] = ObservableDictionary()
    completed: list[bool] = []
    d.on_reset.subscribe(on_completed=lambda: completed.append(True))
    keys_completed: list[bool] = []
    d.keys1.on_reset.subscribe(on_completed=lambda: keys_completed.append(True))

    d.dispose()
    assert completed == [True]
    assert keys_completed == [True]  # key-axis views are disposed too
    d.dispose()  # idempotent
