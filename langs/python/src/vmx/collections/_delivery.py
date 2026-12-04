"""Shared local-then-hub delivery for the hub-publishing collections.

See spec/01-concepts.md §1.4, spec/21-collections.md §2.5 and ADR-0171.
"""

from __future__ import annotations

from collections.abc import Callable

from vmx._first_failure import run_every_step


def deliver_then_publish(deliver: Callable[[], None], publish: Callable[[], None]) -> None:
    """Run the local delivery, then the hub publication, for one committed change.

    A failing local subscriber does not suppress the hub message: *publish*
    still runs, and the first failure is re-raised afterwards. This mirrors
    the failure rule of
    ``vmx.components._container_helpers.deliver_collection_changed``.

    Unlike that helper, this one has no disposal check: *publish* always runs.
    A collection that a local subscriber can dispose during delivery makes
    *publish* skip the hub send once it is disposed, as
    ``ObservableDictionary`` does (#1431).
    """
    run_every_step(deliver, publish)


def notify_then_raise(earlier: BaseException | None, notify: Callable[[], None]) -> None:
    """Run *notify*, then re-raise *earlier*, or else the failure of *notify*.

    *earlier* is a failure that happened before *notify* started, so it takes
    precedence (#1430).
    """
    try:
        notify()
    except BaseException:
        if earlier is None:
            raise
    if earlier is not None:
        raise earlier
