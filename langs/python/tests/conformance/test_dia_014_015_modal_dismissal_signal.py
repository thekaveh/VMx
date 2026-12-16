"""DIA-014..015 — ModalVM dismissal signal (ADR-0319)."""

from __future__ import annotations

import logging

import pytest

from vmx.dialogs import ModalVM


@pytest.mark.conformance("DIA-014")
def test_DIA_014_signal_emits_result_once_inside_dismiss() -> None:
    modal: ModalVM[str] = ModalVM("cancel")
    seen: list[tuple[str, bool, str | None]] = []
    completed: list[bool] = []
    modal.dismissed.subscribe(
        on_next=lambda value: seen.append((value, modal.is_dismissed, modal.result)),
        on_completed=lambda: completed.append(True),
    )

    modal.dismiss("r")

    # Delivered before dismiss returned, with IsDismissed and Result already set.
    assert seen == [("r", True, "r")]
    assert completed == [True]


@pytest.mark.conformance("DIA-014")
def test_DIA_014_later_dismiss_and_dispose_deliver_nothing() -> None:
    modal: ModalVM[str] = ModalVM("cancel")
    seen: list[str] = []
    modal.dismissed.subscribe(on_next=seen.append)

    modal.dismiss("r")
    modal.dismiss("later")
    modal.dispose()

    assert seen == ["r"]
    assert modal.result == "r"


@pytest.mark.conformance("DIA-014")
def test_DIA_014_dispose_on_undismissed_modal_delivers_cancellation_result() -> None:
    modal: ModalVM[str] = ModalVM("cancel")
    seen: list[str] = []
    modal.dismissed.subscribe(on_next=seen.append)

    modal.dispose()

    assert seen == ["cancel"]


@pytest.mark.conformance("DIA-014")
def test_DIA_014_presenter_drops_the_dismissed_modal_in_the_same_turn() -> None:
    modal: ModalVM[str] = ModalVM("cancel")
    stack: list[ModalVM[str]] = [modal]
    modal.dismissed.subscribe(on_next=lambda _: stack.remove(modal))

    modal.dismiss("r")

    # No await between Dismiss and the check: the presenter stack is already empty.
    assert stack == []


@pytest.mark.conformance("DIA-015")
def test_DIA_015_late_subscriber_receives_stored_result_then_completion() -> None:
    modal: ModalVM[str] = ModalVM("cancel")
    modal.dismiss("r")
    seen: list[str] = []
    completed: list[bool] = []

    modal.dismissed.subscribe(on_next=seen.append, on_completed=lambda: completed.append(True))

    assert seen == ["r"]
    assert completed == [True]


@pytest.mark.conformance("DIA-015")
def test_DIA_015_failing_subscriber_is_logged_and_dismiss_still_returns(
    caplog: pytest.LogCaptureFixture,
) -> None:
    modal: ModalVM[str] = ModalVM("cancel")
    seen: list[str] = []

    def fail(_: str) -> None:
        raise RuntimeError("boom")

    modal.dismissed.subscribe(on_next=fail)
    modal.dismissed.subscribe(on_next=seen.append)

    with caplog.at_level(logging.ERROR, logger="vmx.dialogs.modal_vm"):
        # Reaching the next line means dismiss returned normally.
        modal.dismiss("r")

    assert modal.result == "r"
    assert seen == ["r"]
    failures = [
        record
        for record in caplog.records
        if getattr(record, "vmx_channel", None) == "ModalVM.dismissed"
    ]
    assert len(failures) == 1
    assert failures[0].exc_info is not None
    assert isinstance(failures[0].exc_info[1], RuntimeError)


@pytest.mark.conformance("DIA-015")
def test_DIA_015_failing_completion_is_logged_and_other_subscribers_still_complete(
    caplog: pytest.LogCaptureFixture,
) -> None:
    modal: ModalVM[str] = ModalVM("cancel")
    seen: list[str] = []
    completed: list[bool] = []

    def fail() -> None:
        raise RuntimeError("completion boom")

    modal.dismissed.subscribe(on_completed=fail)
    modal.dismissed.subscribe(on_next=seen.append, on_completed=lambda: completed.append(True))

    with caplog.at_level(logging.ERROR, logger="vmx.dialogs.modal_vm"):
        # Reaching the next line means dismiss returned normally.
        modal.dismiss("r")

    assert seen == ["r"]
    assert completed == [True]
    failures = [
        record
        for record in caplog.records
        if getattr(record, "vmx_channel", None) == "ModalVM.dismissed"
    ]
    assert len(failures) == 1
    assert failures[0].exc_info is not None
    assert isinstance(failures[0].exc_info[1], RuntimeError)
