"""FORM-024..029 — declarative reset-after-approval conformance."""

from __future__ import annotations

import asyncio
from dataclasses import dataclass
from threading import Event, Thread

import pytest

from tests.liveness import HANG_GUARD, join_thread, wait_event
from vmx.forms.form_vm import FormVM


@dataclass
class Model:
    value: str
    nested: list[int] | None = None


async def _noop(_: Model) -> None:
    return None


@pytest.mark.asyncio
@pytest.mark.conformance("FORM-024")
async def test_form_024_reset_order_and_approved_payload() -> None:
    order: list[str] = []

    async def persist(model: Model) -> None:
        order.append(f"persist:{model.value}")

    def reset(model: Model) -> Model:
        order.append(f"reset:{model.value}")
        return Model(f"reset:{model.value}")

    form = (
        FormVM[Model]
        .builder()
        .initial(Model("initial"))
        .persister(persist)
        .reset_on_approved(reset)
        .build()
    )

    def approved(model: Model) -> None:
        order.append(f"approved:{model.value}")
        assert form.model == Model("reset:edited")
        assert form.snapshot == Model("reset:edited")
        assert not form.is_dirty

    form.on_approved.subscribe(approved)
    form.set_model(Model("edited"))
    await form.approve_async()

    assert order == ["persist:edited", "reset:edited", "approved:edited"]


@pytest.mark.asyncio
@pytest.mark.conformance("FORM-025")
async def test_form_025_snapshot_validation_and_strict_integration() -> None:
    snapshots: list[Model] = []

    def snapshot(model: Model) -> Model:
        snapshots.append(model)
        return Model(model.value, list(model.nested or []))

    form = (
        FormVM[Model]
        .builder()
        .initial(Model("initial"))
        .persister(_noop)
        .strict(True)
        .snapshotter(snapshot)
        .validator("value", lambda model: "required" if not model.value else None)
        .reset_on_approved(lambda _: Model("", [1]))
        .build()
    )
    snapshots.clear()
    form.set_model(Model("edited"))
    await form.approve_async()

    assert len(snapshots) == 2
    assert form.model == Model("", [1])
    assert form.snapshot == form.model
    assert form.model is not form.snapshot
    assert form.model.nested is not form.snapshot.nested
    assert form.field_error("value") == "required"
    assert not form.is_dirty
    assert not form.approve_command.can_execute()


@pytest.mark.asyncio
@pytest.mark.conformance("FORM-026")
async def test_form_026_reset_failure_is_atomic_and_singly_observed() -> None:
    boom = RuntimeError("reset failed after persistence")
    persisted: list[Model] = []
    approved: list[Model] = []
    direct_errors: list[BaseException] = []

    async def persist(model: Model) -> None:
        persisted.append(model)

    def fail(_: Model) -> Model:
        raise boom

    direct = (
        FormVM[Model]
        .builder()
        .initial(Model("initial"))
        .persister(persist)
        .reset_on_approved(fail)
        .build()
    )
    direct.set_model(Model("edited"))
    direct.on_approved.subscribe(approved.append)
    direct.approve_errors.subscribe(direct_errors.append)

    with pytest.raises(RuntimeError) as caught:
        await direct.approve_async()
    assert caught.value is boom
    assert persisted == [Model("edited")]
    assert direct.model == Model("edited")
    assert direct.snapshot == Model("initial")
    assert direct.is_dirty
    assert approved == []
    assert direct_errors == []

    command_errors: list[BaseException] = []
    command = (
        FormVM[Model]
        .builder()
        .initial(Model("initial"))
        .persister(_noop)
        .reset_on_approved(fail)
        .build()
    )
    command.set_model(Model("edited"))
    observed = asyncio.Event()

    def observe_command_error(error: BaseException) -> None:
        command_errors.append(error)
        observed.set()

    command.approve_errors.subscribe(observe_command_error)
    command.approve_command.execute()
    await asyncio.wait_for(observed.wait(), timeout=HANG_GUARD)
    assert command_errors == [boom]


@pytest.mark.asyncio
@pytest.mark.conformance("FORM-027")
async def test_form_027_reset_skipped_without_successful_approval() -> None:
    reset_inputs: list[Model] = []

    def reset(model: Model) -> Model:
        reset_inputs.append(model)
        return model

    invalid = (
        FormVM[Model]
        .builder()
        .initial(Model(""))
        .persister(_noop)
        .validator("value", lambda model: "required" if not model.value else None)
        .reset_on_approved(reset)
        .build()
    )
    await invalid.approve_async()

    async def fail(_: Model) -> None:
        raise RuntimeError("persist failed")

    failed = (
        FormVM[Model]
        .builder()
        .initial(Model("initial"))
        .persister(fail)
        .reset_on_approved(reset)
        .build()
    )
    with pytest.raises(RuntimeError):
        await failed.approve_async()

    async def cancel(_: Model) -> None:
        raise asyncio.CancelledError

    cancelled = (
        FormVM[Model]
        .builder()
        .initial(Model("initial"))
        .persister(cancel)
        .reset_on_approved(reset)
        .build()
    )
    with pytest.raises(asyncio.CancelledError):
        await cancelled.approve_async()

    denied = (
        FormVM[Model]
        .builder()
        .initial(Model("initial"))
        .persister(_noop)
        .reset_on_approved(reset)
        .build()
    )
    denied.set_model(Model("edited"))
    denied.deny_command.execute()
    assert reset_inputs == []


@pytest.mark.asyncio
@pytest.mark.conformance("FORM-028")
async def test_form_028_disposal_during_persistence_suppresses_reset() -> None:
    gate = asyncio.Event()
    reset_inputs: list[Model] = []
    approved: list[Model] = []

    async def persist(_: Model) -> None:
        await gate.wait()

    def reset(model: Model) -> Model:
        reset_inputs.append(model)
        return model

    form = (
        FormVM[Model]
        .builder()
        .initial(Model("initial"))
        .persister(persist)
        .reset_on_approved(reset)
        .build()
    )
    form.set_model(Model("edited"))
    form.on_approved.subscribe(approved.append)
    task = asyncio.create_task(form.approve_async())
    await asyncio.sleep(0)
    form.dispose()
    gate.set()
    await task

    assert reset_inputs == []
    assert form.model == Model("edited")
    assert form.snapshot == Model("initial")
    assert approved == []


@pytest.mark.asyncio
@pytest.mark.conformance("FORM-029")
async def test_form_029_reset_wins_racing_model_mutation() -> None:
    gate = asyncio.Event()
    persisted: list[Model] = []
    reset_inputs: list[Model] = []
    approved: list[Model] = []

    async def persist(model: Model) -> None:
        persisted.append(model)
        await gate.wait()

    def reset(model: Model) -> Model:
        reset_inputs.append(model)
        return Model(f"reset:{model.value}")

    form = (
        FormVM[Model]
        .builder()
        .initial(Model("initial"))
        .persister(persist)
        .reset_on_approved(reset)
        .build()
    )
    form.on_approved.subscribe(approved.append)
    form.set_model(Model("approved"))
    task = asyncio.create_task(form.approve_async())
    await asyncio.sleep(0)
    form.set_model(Model("racing"))
    gate.set()
    await task

    assert persisted == [Model("approved")]
    assert reset_inputs == [Model("approved")]
    assert approved == [Model("approved")]
    assert form.model == Model("reset:approved")
    assert form.snapshot == Model("reset:approved")
    assert not form.is_dirty


class _CommitBarrierForm(FormVM[Model]):
    def __init__(self) -> None:
        self.commit_reached = Event()
        self.release_commit = Event()
        self.pause_commit = False
        super().__init__(
            Model("initial"),
            _noop,
            reset_on_approved=lambda model: Model(f"reset:{model.value}"),
        )

    def __setattr__(self, name: str, value: object) -> None:
        if name == "_snapshot" and getattr(self, "pause_commit", False):
            self.commit_reached.set()
            assert wait_event(self.release_commit)
        super().__setattr__(name, value)


def test_form_reset_commit_and_approval_observation_are_atomic() -> None:
    form = _CommitBarrierForm()
    observed: list[tuple[Model, Model, bool]] = []
    form.on_approved.subscribe(
        lambda _: observed.append((form.model, form.snapshot, form.is_dirty))
    )
    form.set_model(Model("approved"))
    form.pause_commit = True
    approver = Thread(target=lambda: asyncio.run(form.approve_async()), daemon=True)
    approver.start()
    assert wait_event(form.commit_reached)

    setter = Thread(target=lambda: form.set_model(Model("racing")), daemon=True)
    setter.start()
    form.release_commit.set()
    join_thread(approver)
    join_thread(setter)

    assert not approver.is_alive()
    assert not setter.is_alive()
    assert observed == [(Model("reset:approved"), Model("reset:approved"), False)]
    assert form.model == Model("racing")
    assert form.snapshot == Model("reset:approved")
    assert form.is_dirty


@pytest.mark.asyncio
async def test_reset_error_observer_mutation_runs_after_pristine_approval() -> None:
    form = FormVM(
        Model("saved"),
        _noop,
        validators={"value": lambda model: "required" if not model.value else None},
        reset_on_approved=lambda _: Model(""),
    )
    observed: list[tuple[Model, Model, Model, bool]] = []
    form.errors_changed.subscribe(lambda _: form.set_model(Model("reentrant")))
    form.on_approved.subscribe(
        lambda approved: observed.append((approved, form.model, form.snapshot, form.is_dirty))
    )

    await form.approve_async()

    assert observed == [(Model("saved"), Model(""), Model(""), False)]
    assert form.model == Model("reentrant")
    assert form.snapshot == Model("")
    assert form.is_dirty


@pytest.mark.asyncio
async def test_dispose_from_reset_error_observer_stops_remaining_publication() -> None:
    form = FormVM(
        Model("initial"),
        _noop,
        validators={"value": lambda model: "required" if model.value == "" else None},
        reset_on_approved=lambda _: Model(""),
    )
    form.set_model(Model("saved"))
    approved: list[Model] = []
    form.on_approved.subscribe(approved.append)
    form.errors_changed.subscribe(lambda _: form.dispose())

    await form.approve_async()

    assert form.model == Model("")
    assert form.snapshot == Model("")
    assert approved == []
