"""FORM-047..050 — FormVM reset without persisting.

Per spec/20-form-vm.md §5.6. A reset replaces the model and the snapshot
together, revalidates, and never persists. Every wait is bounded so a
regression fails instead of hanging.
"""

from __future__ import annotations

import asyncio
import dataclasses
from typing import Any

import pytest

from tests.liveness import HANG_GUARD
from vmx.forms import FormVM
from vmx.messages import FormRevertedMessage, PropertyChangedMessage
from vmx.services.message_hub import MessageHub


@dataclasses.dataclass(frozen=True)
class Model:
    value: str


def _required(model: Model) -> str | None:
    return "required" if not model.value else None


async def _persist(_: Model) -> None:
    return None


# ---------------------------------------------------------------------------
# FORM-047 — reset replaces the model and the snapshot without persisting
# ---------------------------------------------------------------------------


@pytest.mark.conformance("FORM-047")
async def test_form_047_reset_replaces_model_and_snapshot_without_persisting() -> None:
    persisted: list[Model] = []

    async def persist(model: Model) -> None:
        persisted.append(model)

    hub: MessageHub[Any] = MessageHub()
    form = FormVM(
        Model("saved"),
        persist,
        hub=hub,
        strict=True,
        validators={"value": _required},
    )
    form.set_model(Model(""))
    assert form.is_dirty
    assert not form.is_valid

    trace: list[str] = []
    form.errors_changed.subscribe(lambda _: trace.append("errors"))
    form.approve_command.can_execute_changed.subscribe(lambda _: trace.append("can_execute"))

    def observe(message: Any) -> None:
        if isinstance(message, FormRevertedMessage):
            trace.append("reverted")
        elif (
            isinstance(message, PropertyChangedMessage)
            and message.sender is form
            and message.property_name == "model"
        ):
            trace.append("model")

    hub.messages.subscribe(observe)
    trace.clear()

    form.reset(Model("record"))

    assert form.model == Model("record")
    assert form.snapshot == Model("record")
    assert not form.is_dirty
    assert form.errors == {}
    assert persisted == []
    assert trace == ["errors", "can_execute", "model"]

    # A reset to a model equal to the current one still commits, and publishes
    # only the model message: nothing it changed is an error map or validity.
    retained = form.model
    trace.clear()
    form.reset(Model("record"))
    assert form.model is not retained
    assert trace == ["model"]
    assert persisted == []


# ---------------------------------------------------------------------------
# FORM-048 — reset is failure-atomic and inert after disposal
# ---------------------------------------------------------------------------


@pytest.mark.conformance("FORM-048")
async def test_form_048_reset_is_failure_atomic_and_inert_after_dispose() -> None:
    validated: list[str] = []

    def validate(model: Model) -> str | None:
        validated.append(model.value)
        if model.value == "boom":
            raise RuntimeError("validator failed")
        return _required(model)

    hub: MessageHub[Any] = MessageHub()
    messages: list[Any] = []
    hub.messages.subscribe(messages.append)
    form = FormVM(
        Model("saved"),
        _persist,
        hub=hub,
        strict=True,
        validators={"value": validate},
    )
    form.set_model(Model("edited"))
    errors_seen: list[dict[str, str]] = []
    form.errors_changed.subscribe(errors_seen.append)
    messages.clear()

    before = (form.model, form.snapshot, form.errors, form.is_dirty)
    with pytest.raises(RuntimeError, match="validator failed"):
        form.reset(Model("boom"))
    assert (form.model, form.snapshot, form.errors, form.is_dirty) == before
    assert messages == []
    assert errors_seen == []

    with pytest.raises(ValueError, match="must not be None"):
        form.reset(None)  # type: ignore[arg-type]
    assert form.model == Model("edited")

    form.dispose()
    validated.clear()
    form.reset(Model("late"))
    assert validated == []
    assert form.model == Model("edited")
    assert form.snapshot == Model("saved")
    assert messages == []
    assert errors_seen == []


# ---------------------------------------------------------------------------
# FORM-049 — a reset during an in-flight approval supersedes the post-persist commit
# ---------------------------------------------------------------------------


@pytest.mark.conformance("FORM-049")
@pytest.mark.parametrize("with_reset_on_approved", [True, False])
async def test_form_049_reset_during_flight_supersedes_post_persist_commit(
    with_reset_on_approved: bool,
) -> None:
    entered = asyncio.Event()
    release = asyncio.Event()
    persisted: list[Model] = []

    async def persist(model: Model) -> None:
        persisted.append(model)
        entered.set()
        await release.wait()

    reset_calls: list[Model] = []

    def reset_on_approved(model: Model) -> Model:
        reset_calls.append(model)
        return Model("derived")

    form = FormVM(
        Model("saved"),
        persist,
        reset_on_approved=reset_on_approved if with_reset_on_approved else None,
    )
    form.set_model(Model("a"))
    approved: list[Model] = []
    form.on_approved.subscribe(approved.append)

    approval = asyncio.create_task(form.approve_async())
    await asyncio.wait_for(entered.wait(), HANG_GUARD)
    form.reset(Model("b"))
    assert form.model == Model("b")
    assert form.snapshot == Model("b")

    release.set()
    await asyncio.wait_for(approval, HANG_GUARD)

    assert persisted == [Model("a")]
    assert reset_calls == []
    assert approved == [Model("a")]
    assert form.model == Model("b")
    assert form.snapshot == Model("b")
    assert not form.is_dirty
    assert form.approve_command.can_execute()


# ---------------------------------------------------------------------------
# FORM-050 — a reset from the post-persist commit or an OnApproved subscriber
# ---------------------------------------------------------------------------


@pytest.mark.conformance("FORM-050")
async def test_form_050_reset_from_reset_on_approved_is_queued_after_on_approved() -> None:
    def reset_on_approved(_: Model) -> Model:
        form.reset(Model("c"))
        return Model("derived")

    form = FormVM(Model("saved"), _persist, reset_on_approved=reset_on_approved)
    form.set_model(Model("a"))
    seen: list[tuple[Model, Model]] = []
    form.on_approved.subscribe(lambda _: seen.append((form.model, form.snapshot)))

    await form.approve_async()

    assert seen == [(Model("derived"), Model("derived"))]
    assert form.model == Model("c")
    assert form.snapshot == Model("c")


@pytest.mark.conformance("FORM-050")
async def test_form_050_reset_from_on_approved_subscriber_commits_before_it_returns() -> None:
    form = FormVM(Model("saved"), _persist)
    form.set_model(Model("a"))
    observed: list[tuple[Model, Model]] = []

    def on_approved(_: Model) -> None:
        form.reset(Model("d"))
        observed.append((form.model, form.snapshot))

    form.on_approved.subscribe(on_approved)

    await form.approve_async()

    assert observed == [(Model("d"), Model("d"))]
    assert form.model == Model("d")
    assert form.snapshot == Model("d")
