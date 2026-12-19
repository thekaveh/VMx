"""CMDD-021 and CMDD-022 — a command wrapper reports the blocked reason of its inner commands.

A ``DecoratorCommand`` and a ``ConfirmationDecoratorCommand`` report their inner command's
reason. A ``CompositeCommand`` reports its first child's reason only while no child can
execute. A disposed wrapper reports no reason and reads no inner command. Per
spec/04-commands.md §5.1 (ADR-0330), §8.1 to §8.3 and ADR-0331.
"""

from __future__ import annotations

from typing import cast

import pytest

from vmx.commands import (
    CompositeCommand,
    ConfirmationDecoratorCommand,
    DecoratorCommand,
    RelayCommand,
    RelayCommandOf,
)
from vmx.commands.protocols import Command


async def _confirm() -> bool:
    return True


def _wrap(kind: str, inner: Command) -> DecoratorCommand | ConfirmationDecoratorCommand:
    if kind == "decorator":
        return DecoratorCommand(inner)
    return ConfirmationDecoratorCommand(inner, _confirm)


def _locked_for_x(parameter: object | None) -> str | None:
    return "locked" if parameter == "x" else None


# ---------------------------------------------------------------------------
# CMDD-021 — a decorator reports its inner command's blocked reason
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CMDD-021")
@pytest.mark.parametrize("kind", ["decorator", "confirmation"])
def test_CMDD_021_decorator_reports_inner_reason_then_none_when_disposed(kind: str) -> None:
    reads: list[int] = []

    def reason() -> str | None:
        reads.append(1)
        return "locked"

    inner = RelayCommand.builder().task(lambda: None).blocked_reason(reason).build()
    wrapper = _wrap(kind, inner)

    assert wrapper.blocked_reason() == "locked"
    assert wrapper.can_execute() is False

    wrapper.dispose()
    reads_before = len(reads)
    assert wrapper.blocked_reason() is None
    assert len(reads) == reads_before, "a disposed decorator must not read the inner reason"


@pytest.mark.conformance("CMDD-021")
@pytest.mark.parametrize("kind", ["decorator", "confirmation"])
def test_CMDD_021_decorator_forwards_the_parameter_to_the_inner_reason(kind: str) -> None:
    inner = RelayCommandOf[object].builder().blocked_reason(_locked_for_x).build()
    # The wrappers are typed for ``Command``. A parameterized command takes a
    # required parameter (#1594), so it is wrapped through a cast; the wrapper
    # still forwards the parameter at run time.
    wrapper = _wrap(kind, cast(Command, inner))

    assert wrapper.blocked_reason("x") == "locked"
    assert wrapper.blocked_reason("y") is None


@pytest.mark.conformance("CMDD-021")
@pytest.mark.parametrize("kind", ["decorator", "confirmation"])
def test_CMDD_021_decorator_reports_none_when_the_inner_reason_read_disposes_it(kind: str) -> None:
    wrappers: list[DecoratorCommand | ConfirmationDecoratorCommand] = []

    def reason() -> str | None:
        if wrappers:
            wrappers[0].dispose()
        return "locked"

    inner = RelayCommand.builder().task(lambda: None).blocked_reason(reason).build()
    wrappers.append(_wrap(kind, inner))

    assert wrappers[0].blocked_reason() is None


# ---------------------------------------------------------------------------
# CMDD-022 — a composite reports a blocked reason only when every child is blocked
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CMDD-022")
def test_CMDD_022_composite_reports_first_child_reason_until_a_child_unblocks() -> None:
    reason_b: str | None = "b"
    a = RelayCommand.builder().task(lambda: None).blocked_reason(lambda: "a").build()
    b = RelayCommand.builder().task(lambda: None).blocked_reason(lambda: reason_b).build()
    composite = CompositeCommand(a, b)
    notifications: list[None] = []
    composite.can_execute_changed.subscribe(notifications.append)

    assert composite.can_execute() is False
    assert composite.blocked_reason() == "a"

    reason_b = None
    b.raise_can_execute_changed()
    assert len(notifications) == 1
    assert composite.can_execute() is True
    assert composite.blocked_reason() is None


@pytest.mark.conformance("CMDD-022")
def test_CMDD_022_composite_skips_a_child_without_a_reason() -> None:
    plain = RelayCommand.builder().task(lambda: None).predicate(lambda: False).build()
    blocked = RelayCommand.builder().task(lambda: None).blocked_reason(lambda: "b").build()
    composite = CompositeCommand(plain, blocked)

    assert composite.can_execute() is False
    assert composite.blocked_reason() == "b"


@pytest.mark.conformance("CMDD-022")
def test_CMDD_022_disposed_composite_reports_none_and_reads_no_child() -> None:
    reads: list[int] = []

    def reason() -> str | None:
        reads.append(1)
        return "a"

    child = RelayCommand.builder().task(lambda: None).blocked_reason(reason).build()
    composite = CompositeCommand(child)
    assert composite.blocked_reason() == "a"

    composite.dispose()
    reads_before = len(reads)
    assert composite.blocked_reason() is None
    assert len(reads) == reads_before, "a disposed composite must not read its children"


@pytest.mark.conformance("CMDD-022")
def test_CMDD_022_composite_forwards_the_parameter_to_its_children() -> None:
    inner = RelayCommandOf[object].builder().blocked_reason(_locked_for_x).build()
    # A parameterized command is wrapped through a cast, as in CMDD-021 (#1594).
    composite = CompositeCommand(cast(Command, inner))

    assert composite.blocked_reason("x") == "locked"
    assert composite.blocked_reason("y") is None
