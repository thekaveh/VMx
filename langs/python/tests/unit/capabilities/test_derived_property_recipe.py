"""Recipe test for many typed sources (ADR-0357). No conformance ID."""

from __future__ import annotations

import datetime as dt

import reactivex as rx
from reactivex.subject import BehaviorSubject

from vmx import from_two


def test_six_typed_sources_recompute_on_every_source() -> None:
    # docs-snippet:start derived-six-sources
    name = BehaviorSubject("ada")
    count = BehaviorSubject(1)
    tags: BehaviorSubject[tuple[str, ...]] = BehaviorSubject(("x",))
    pinned = BehaviorSubject(False)
    updated = BehaviorSubject(dt.datetime(2026, 1, 1))
    ident = BehaviorSubject(7)
    summary = from_two(
        rx.combine_latest(name, count, tags, pinned),
        rx.combine_latest(updated, ident),
        lambda head, tail: (
            f"{head[0].upper()}:{head[1] + 1}:{','.join(head[2])}:{head[3]}"
            f":{tail[0].year}:{tail[1]}"
        ),
    )
    # docs-snippet:end derived-six-sources

    trace = [summary.value]
    name.on_next("bob")
    trace.append(summary.value)
    count.on_next(2)
    trace.append(summary.value)
    tags.on_next(("x", "y"))
    trace.append(summary.value)
    pinned.on_next(True)
    trace.append(summary.value)
    updated.on_next(dt.datetime(2027, 1, 1))
    trace.append(summary.value)
    ident.on_next(8)
    trace.append(summary.value)

    assert trace == [
        "ADA:2:x:False:2026:7",
        "BOB:2:x:False:2026:7",
        "BOB:3:x:False:2026:7",
        "BOB:3:x,y:False:2026:7",
        "BOB:3:x,y:True:2026:7",
        "BOB:3:x,y:True:2027:7",
        "BOB:3:x,y:True:2027:8",
    ]

    summary.dispose()
    assert not name.observers
