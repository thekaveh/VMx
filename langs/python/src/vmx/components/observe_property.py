"""Typed value stream of one view-model property (spec chapter 05 §2.4, ADR-0335).

``observe_property`` reads the VM-local ``property_changed`` surface (chapter 05
§2.1), not the message hub. Each subscription first emits the property's current
value, then each value that differs from the one before it.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import TYPE_CHECKING, Any, TypeVar, overload

import reactivex as rx
from reactivex.abc import DisposableBase, ObserverBase, SchedulerBase
from reactivex.disposable import Disposable

from vmx.lifecycle.status import ConstructionStatus

if TYPE_CHECKING:
    from vmx.components.protocols import ComponentVMProto

TSource = TypeVar("TSource", bound="ComponentVMProto")
TValue = TypeVar("TValue")


@overload
def observe_property(
    source: TSource,
    property_name: str,
    getter: Callable[[TSource], TValue],
    *,
    equality: Callable[[TValue, TValue], bool] | None = None,
) -> rx.Observable[TValue]: ...


@overload
def observe_property(
    source: TSource,
    property_name: str,
    getter: None = None,
    *,
    equality: Callable[[Any, Any], bool] | None = None,
) -> rx.Observable[Any]: ...


def observe_property(
    source: TSource,
    property_name: str,
    getter: Callable[[TSource], Any] | None = None,
    *,
    equality: Callable[[Any, Any], bool] | None = None,
) -> rx.Observable[Any]:
    """Return a cold stream of the value of *property_name* on *source*.

    Each subscription attaches to ``source.property_changed`` first, then reads
    the property and emits that value before ``subscribe`` returns. Afterwards
    it reads the property again for each notification named *property_name* and
    emits the value only when ``equality`` (default ``==``) reports a change.

    *getter* reads the value; without it the stream reads ``getattr(source,
    property_name)``. A getter or equality failure ends that subscription with
    an error. The stream completes when the source's disposal completes its
    ``property_changed``, and a subscription made after disposal completes at
    once with no value. Disposing the subscription detaches it; the helper
    registers nothing on the source.
    """
    read: Callable[[TSource], Any] = (
        getter if getter is not None else (lambda vm: getattr(vm, property_name))
    )
    equal: Callable[[Any, Any], bool] = (lambda a, b: a == b) if equality is None else equality

    def subscribe(
        observer: ObserverBase[Any], scheduler: SchedulerBase | None = None
    ) -> DisposableBase:
        if source.status is ConstructionStatus.DISPOSED:
            observer.on_completed()
            return Disposable()

        active = True
        established = False
        baseline: Any = None
        upstream: DisposableBase | None = None

        def fail(error: Exception) -> None:
            nonlocal active
            if not active:
                return
            active = False
            if upstream is not None:
                upstream.dispose()
            observer.on_error(error)

        def on_completed() -> None:
            nonlocal active
            if active:
                active = False
                observer.on_completed()

        def on_name(name: object) -> None:
            nonlocal baseline
            # Notifications before the baseline is read belong to the baseline read.
            if not active or not established or name != property_name:
                return
            try:
                value = read(source)
                if equal(baseline, value):
                    return
            except Exception as error:
                fail(error)
                return
            baseline = value
            observer.on_next(value)

        # Attach before the first read, so a change made after the read is not lost.
        upstream = source.property_changed.subscribe(
            on_next=on_name, on_error=fail, on_completed=on_completed
        )
        if active:
            try:
                baseline = read(source)
            except Exception as error:
                fail(error)
            else:
                if active:
                    established = True
                    observer.on_next(baseline)

        def dispose() -> None:
            nonlocal active
            active = False
            if upstream is not None:
                upstream.dispose()

        return Disposable(dispose)

    return rx.create(subscribe)
