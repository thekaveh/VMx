"""ChangeSet marks from several threads (spec/21 §10.4, ADR-0309) and disposal (ADR-0398)."""

from __future__ import annotations

import threading

import pytest

from vmx.collections.change_set import ChangeSet


def test_four_threads_marking_distinct_keys_are_all_taken_in_one_take() -> None:
    """Four threads mark 1,000 distinct keys each; one take holds all 4,000.

    The first mark makes the empty set non-empty, and no take runs while the
    threads mark, so pending emits exactly once.
    """
    sut: ChangeSet[tuple[int, int]] = ChangeSet()
    emissions: list[None] = []
    sut.pending.subscribe(lambda _: emissions.append(None))

    def mark_range(thread_index: int) -> None:
        for i in range(1000):
            sut.mark_added((thread_index, i))

    threads = [threading.Thread(target=mark_range, args=(t,)) for t in range(4)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()

    diff = sut.take()
    assert len(diff.added) == 4000
    assert len(set(diff.added)) == 4000
    assert diff.changed == ()
    assert diff.removed == ()
    assert len(emissions) == 1


def test_dispose_completes_every_subscriber_then_raises_the_first_failure() -> None:
    sut: ChangeSet[int] = ChangeSet()
    completed: list[None] = []

    def fail() -> None:
        raise RuntimeError("A")

    sut.pending.subscribe(on_completed=fail)
    sut.pending.subscribe(on_completed=lambda: completed.append(None))

    with pytest.raises(RuntimeError, match="A"):
        sut.dispose()

    assert len(completed) == 1
    sut.dispose()
