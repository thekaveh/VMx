"""Unit tests for :func:`notes_showcase.views.adapter.bind_derived_property`
and :func:`on_derived_change` (Phase 5.b binding-gap #3).
"""

from __future__ import annotations

from reactivex.subject import BehaviorSubject
from textual.widgets import Static
from vmx import from_sources

from notes_showcase.views.adapter import bind_derived_property, on_derived_change


def test_bind_derived_property_seeds_widget_from_current_value() -> None:
    src: BehaviorSubject[str] = BehaviorSubject("hello")
    derived = from_sources(src, transform=lambda v: f"<{v}>")
    widget = Static()

    sub = bind_derived_property(widget, "renderable", derived)
    try:
        assert str(widget.content) == "<hello>"
    finally:
        sub.dispose()
        derived.dispose()
        src.on_completed()
        src.dispose()


def test_bind_derived_property_updates_widget_on_value_change() -> None:
    src: BehaviorSubject[int] = BehaviorSubject(1)
    derived = from_sources(src, transform=lambda v: v * 10)
    widget = Static()

    sub = bind_derived_property(widget, "renderable", derived)
    try:
        assert str(widget.content) == "10"
        src.on_next(5)
        assert str(widget.content) == "50"
        src.on_next(7)
        assert str(widget.content) == "70"
    finally:
        sub.dispose()
        derived.dispose()
        src.on_completed()
        src.dispose()


def test_on_derived_change_fires_callback_immediately_and_on_change() -> None:
    src: BehaviorSubject[str] = BehaviorSubject("a")
    derived = from_sources(src, transform=lambda v: v.upper())
    captured: list[str] = []

    sub = on_derived_change(derived, lambda v: captured.append(v))
    try:
        # Immediate seed call.
        assert captured == ["A"]
        src.on_next("b")
        assert captured == ["A", "B"]
        src.on_next("c")
        assert captured == ["A", "B", "C"]
    finally:
        sub.dispose()
        derived.dispose()
        src.on_completed()
        src.dispose()


def test_on_derived_change_fires_callback_for_a_first_value_after_binding() -> None:
    from reactivex.subject import Subject

    src: Subject[str] = Subject()
    derived = from_sources(src, transform=lambda v: v.upper())
    captured: list[str] = []

    sub = on_derived_change(derived, captured.append)
    try:
        assert captured == []
        src.on_next("a")
        assert captured == ["A"]
    finally:
        sub.dispose()
        derived.dispose()
        src.on_completed()
        src.dispose()


def test_bind_derived_property_shows_a_first_value_after_binding() -> None:
    """A DerivedProperty fed by a plain ``Subject`` (no replay) has no value
    at bind time. The bridge leaves the widget attribute at its construction
    default, and shows the first value when it arrives.
    """
    from reactivex.subject import Subject

    src: Subject[str] = Subject()
    derived = from_sources(src, transform=lambda v: f"!{v}!")

    class _Stub:
        text: str = "placeholder"

    widget = _Stub()
    sub = bind_derived_property(widget, "text", derived)
    try:
        # No source emission → widget attr left at construction default.
        assert widget.text == "placeholder"
        src.on_next("first")
        assert widget.text == "!first!"
        src.on_next("second")
        assert widget.text == "!second!"
    finally:
        sub.dispose()
        derived.dispose()
        src.on_completed()
        src.dispose()
