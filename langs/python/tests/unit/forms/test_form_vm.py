"""Unit tests for FormVM — edge cases and implementation details.

Conformance-level tests live in tests/conformance/test_form_001_to_010_form_vm.py.
"""

from __future__ import annotations

import dataclasses
from threading import Event, Thread
from typing import Any

import pytest
from reactivex.subject import Subject

from tests.liveness import HANG_GUARD, join_thread, wait_event
from vmx.forms import FormVM
from vmx.messages import FormRevertedMessage, PropertyChangedMessage
from vmx.services.message_hub import MessageHub

# ---------------------------------------------------------------------------
# Shared model
# ---------------------------------------------------------------------------


@dataclasses.dataclass(frozen=True)
class Model:
    name: str
    value: int


async def _noop(m: Model) -> None:
    pass


# A model with a NESTED mutable object, for default-snapshot deep-copy tests.
@dataclasses.dataclass
class Inner:
    tag: str


@dataclasses.dataclass
class Nested:
    label: str
    inner: Inner


async def _noop_nested(m: Nested) -> None:
    pass


def _make(initial: Model | None = None) -> FormVM[Model]:
    return FormVM(initial or Model("A", 1), _noop)


# ---------------------------------------------------------------------------
# Construction guards
# ---------------------------------------------------------------------------


def test_constructor_rejects_none_initial() -> None:
    with pytest.raises(ValueError, match="initial must not be None"):
        FormVM[Model](None, _noop)  # type: ignore[arg-type]


def test_constructor_rejects_none_persister() -> None:
    with pytest.raises(ValueError, match="persister must not be None"):
        FormVM(Model("A", 1), None)  # type: ignore[arg-type]


# ---------------------------------------------------------------------------
# Snapshot
# ---------------------------------------------------------------------------


def test_snapshot_is_value_equal_to_initial() -> None:
    initial = Model("Alice", 1)
    sut = _make(initial)
    assert sut.snapshot == initial


def test_default_snapshot_is_deep_so_nested_mutation_is_dirty() -> None:
    """A mutation to a NESTED object must make the form dirty (VMX-010).

    The default snapshotter must deep-copy so the snapshot does not share the
    nested object with the live model; otherwise an in-place mutation of the
    nested object is invisible to ``is_dirty`` (was falsely clean).
    """
    sut: FormVM[Nested] = FormVM(Nested("L", Inner("X")), _noop_nested)
    assert sut.is_dirty is False

    sut.model.inner.tag = "Y"  # mutate nested object in place

    assert sut.is_dirty is True


def test_default_snapshot_deny_restores_nested_mutation() -> None:
    """``deny``/revert must restore a nested object to its snapshot value (VMX-010)."""
    sut: FormVM[Nested] = FormVM(Nested("L", Inner("X")), _noop_nested)
    sut.model.inner.tag = "Y"

    sut.deny_command.execute()

    assert sut.model.inner.tag == "X", "nested object restored on deny"
    assert sut.is_dirty is False


def test_injected_snapshotter_overrides_deep_default() -> None:
    """The injectable snapshotter hook still overrides the deep default."""
    calls: list[Nested] = []

    def snapshotter(m: Nested) -> Nested:
        calls.append(m)
        return Nested(m.label, Inner(m.inner.tag))

    sut: FormVM[Nested] = FormVM(Nested("L", Inner("X")), _noop_nested, snapshotter=snapshotter)
    assert len(calls) == 1, "injected snapshotter used at construction, not deepcopy"

    sut.model.inner.tag = "Y"
    assert sut.is_dirty is True


def test_custom_snapshotter_applied_at_construction() -> None:
    calls: list[Model] = []

    def snapshotter(m: Model) -> Model:
        calls.append(m)
        return dataclasses.replace(m, name=m.name + "-snap")

    initial = Model("Alice", 1)
    sut: FormVM[Model] = FormVM(initial, _noop, snapshotter=snapshotter)

    assert len(calls) == 1, "snapshotter called once during construction"
    assert sut.snapshot.name == "Alice-snap"


def test_custom_snapshotter_applied_on_deny() -> None:
    snap_calls: list[Model] = []

    def snapshotter(m: Model) -> Model:
        snap_calls.append(m)
        return dataclasses.replace(m, name=m.name)

    sut: FormVM[Model] = FormVM(Model("A", 1), _noop, snapshotter=snapshotter)
    snap_calls.clear()  # reset after construction

    sut.set_model(Model("B", 2))
    sut.deny_command.execute()

    assert len(snap_calls) == 1, "snapshotter called on deny"


# ---------------------------------------------------------------------------
# SetModel
# ---------------------------------------------------------------------------


def test_set_model_rejects_none() -> None:
    sut = _make()
    with pytest.raises(ValueError, match="model must not be None"):
        sut.set_model(None)  # type: ignore[arg-type]


def test_set_model_multiple_times_tracks_latest() -> None:
    sut = _make()
    sut.set_model(Model("B", 2))
    sut.set_model(Model("C", 3))
    assert sut.model == Model("C", 3)
    assert sut.is_dirty is True


# ---------------------------------------------------------------------------
# DenyCommand
# ---------------------------------------------------------------------------


def test_deny_command_can_execute_is_always_true() -> None:
    sut = _make()
    assert sut.deny_command.can_execute() is True


def test_deny_command_publishes_hub_messages_even_when_not_dirty() -> None:
    hub: MessageHub[Any] = MessageHub()
    messages: list[Any] = []
    sub = hub.messages.subscribe(messages.append)

    sut: FormVM[Model] = FormVM(Model("A", 1), _noop, hub=hub)
    # Not dirty; deny still sends hub messages.
    sut.deny_command.execute()

    sub.dispose()
    assert len(messages) == 2, "hub messages sent even when model == snapshot"


# ---------------------------------------------------------------------------
# ApproveAsync — multiple rounds
# ---------------------------------------------------------------------------


async def test_approve_advances_snapshot_across_multiple_rounds() -> None:
    sut = _make()

    sut.set_model(Model("B", 2))
    await sut.approve_async()
    assert sut.snapshot == Model("B", 2)

    sut.set_model(Model("C", 3))
    await sut.approve_async()
    assert sut.snapshot == Model("C", 3)
    assert sut.is_dirty is False


async def test_approve_when_not_dirty_fires_on_approved() -> None:
    """Non-strict mode allows re-approval without mutation."""
    approved: list[Model] = []
    sut = _make()
    sub = sut.on_approved.subscribe(approved.append)

    await sut.approve_async()  # Not dirty — but still allowed in non-strict mode.

    assert len(approved) == 1, "on_approved fires even when not dirty in non-strict mode"
    sub.dispose()


async def test_approve_persister_receives_current_model() -> None:
    received: list[Model] = []

    async def persister(m: Model) -> None:
        received.append(m)

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)
    updated = Model("B", 2)
    sut.set_model(updated)
    await sut.approve_async()

    assert received == [updated]


# ---------------------------------------------------------------------------
# Strict mode: CanExecuteChanged transitions
# ---------------------------------------------------------------------------


def test_strict_mode_can_execute_changed_fires_on_set_model() -> None:
    async def persister(m: Model) -> None:
        pass

    sut: FormVM[Model] = FormVM(Model("A", 1), persister, strict=True)
    fired: list[None] = []
    sut.approve_command.can_execute_changed.subscribe(fired.append)

    sut.set_model(Model("B", 2))  # becomes dirty → CanExecuteChanged
    assert len(fired) >= 1, "CanExecuteChanged fired when is_dirty transitions True"


def test_strict_mode_can_execute_changed_fires_on_deny() -> None:
    async def persister(m: Model) -> None:
        pass

    sut: FormVM[Model] = FormVM(Model("A", 1), persister, strict=True)
    sut.set_model(Model("B", 2))  # make dirty

    fired: list[None] = []
    sut.approve_command.can_execute_changed.subscribe(fired.append)

    sut.deny_command.execute()  # becomes pristine → CanExecuteChanged
    assert len(fired) >= 1, "CanExecuteChanged fired when is_dirty transitions False on deny"


# ---------------------------------------------------------------------------
# Hub message sender identity
# ---------------------------------------------------------------------------


def test_hub_messages_sender_is_form_vm_instance() -> None:
    hub: MessageHub[Any] = MessageHub()
    messages: list[Any] = []
    sub = hub.messages.subscribe(messages.append)

    sut: FormVM[Model] = FormVM(Model("A", 1), _noop, hub=hub)
    sut.set_model(Model("B", 2))
    sut.deny_command.execute()

    sub.dispose()

    revert = next(m for m in messages if isinstance(m, FormRevertedMessage))
    assert revert.sender is sut

    prop_change = next(m for m in messages if isinstance(m, PropertyChangedMessage))
    assert prop_change.sender is sut
    assert prop_change.property_name == "model"


# ---------------------------------------------------------------------------
# on_approved observable completes on dispose
# ---------------------------------------------------------------------------


def test_on_approved_completes_on_dispose() -> None:
    completed: list[bool] = []
    sut = _make()
    sut.on_approved.subscribe(on_completed=lambda: completed.append(True))

    sut.dispose()
    assert len(completed) == 1, "on_approved observable completes on dispose"


def test_dispose_is_idempotent() -> None:
    """Second dispose must be a no-op, not a reactivex DisposedException."""
    sut = _make()
    sut.dispose()
    sut.dispose()


def test_deny_after_dispose_is_noop() -> None:
    """Deny on a disposed form must not raise and must not revert the model."""
    sut = _make()
    sut.set_model(Model("B", 2))
    sut.dispose()

    sut.deny_command.execute()

    assert sut.model == Model("B", 2)


def test_concurrent_dispose_during_a_deny_preparation_returns_and_the_deny_commits_nothing() -> (
    None
):
    # spec/20 §5.4, §10, ADR-0215: a dispose() from another thread during the
    # preparation returns at once; the teardown runs when the deny returns.
    snapshot_started = Event()
    release_snapshot = Event()
    dispose_finished = Event()
    pause_snapshot = False
    completed: list[str] = []

    def snapshotter(model: Model) -> Model:
        if pause_snapshot:
            snapshot_started.set()
            assert wait_event(release_snapshot)
        return model

    sut = FormVM(Model("A", 1), _noop, snapshotter=snapshotter)
    sut.set_model(Model("B", 2))
    sut.errors_changed.subscribe(on_completed=lambda: completed.append("errors"))
    pause_snapshot = True

    denier = Thread(target=sut.deny_command.execute, daemon=True)
    denier.start()
    assert wait_event(snapshot_started)

    def _dispose() -> None:
        sut.dispose()
        dispose_finished.set()

    disposer = Thread(
        target=_dispose,
        daemon=True,
    )
    disposer.start()
    try:
        assert wait_event(dispose_finished, HANG_GUARD)
        completed_during_snapshot = bool(completed)
    finally:
        release_snapshot.set()

    join_thread(denier)
    join_thread(disposer)

    assert not denier.is_alive()
    assert not disposer.is_alive()
    assert not completed_during_snapshot
    assert completed == ["errors"]
    assert sut.model == Model("B", 2)


async def test_approve_after_dispose_does_not_invoke_persister() -> None:
    """Approve on a disposed form is a full no-op — the persister is an
    external side effect and must not run (symmetric with the deny guard)."""
    persisted: list[Model] = []

    async def persister(m: Model) -> None:
        persisted.append(m)

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)
    sut.dispose()

    await sut.approve_async()

    assert persisted == []


def test_approve_error_emission_finishes_before_concurrent_dispose_tears_down() -> None:
    """The delivery opens no publication scope (spec/20 §5.5, ADR-0176).

    A concurrent dispose returns at once, and the teardown waits until the
    delivery returns, so no channel completes during it.
    """
    emission_started = Event()
    release_emission = Event()
    dispose_finished = Event()
    completed = Event()

    class BlockingSubject(Subject[BaseException]):
        def on_next(self, value: BaseException) -> None:
            emission_started.set()
            assert wait_event(release_emission)
            super().on_next(value)

    sut = _make()
    subject = BlockingSubject()
    observed: list[BaseException] = []
    subject.subscribe(observed.append, on_completed=completed.set)
    sut._approve_errors = subject
    failure = RuntimeError("persist failed")
    emission_failures: list[BaseException] = []

    def emit() -> None:
        try:
            sut._emit_approve_error(failure)
        except BaseException as error:
            emission_failures.append(error)

    emitter = Thread(target=emit, daemon=True)
    emitter.start()
    assert wait_event(emission_started)

    def _dispose() -> None:
        sut.dispose()
        dispose_finished.set()

    disposer = Thread(
        target=_dispose,
        daemon=True,
    )
    disposer.start()
    try:
        assert wait_event(dispose_finished)
        torn_down_during_emission = completed.wait(0.1)
    finally:
        release_emission.set()

    join_thread(emitter)
    join_thread(disposer)

    assert not emitter.is_alive()
    assert not disposer.is_alive()
    assert not torn_down_during_emission
    assert completed.is_set()
    assert emission_failures == []
    assert observed == [failure]


def test_builder_snapshotter_is_used() -> None:
    """The builder's snapshotter setter reaches the FormVM (was ctor-only tested)."""
    snaps: list[Model] = []

    def snap(m: Model) -> Model:
        snaps.append(m)
        return Model(m.name, m.value)

    sut = FormVM[Model].builder().initial(Model("A", 1)).persister(_noop).snapshotter(snap).build()

    assert snaps, "snapshotter runs for the initial snapshot"
    assert sut.snapshot is not sut.model


async def test_dispose_during_inflight_approve_does_not_raise() -> None:
    """dispose() during the persister await must not raise DisposedException
    from the completed subjects (mirrors the C# post-await guard)."""
    import asyncio

    gate: asyncio.Future[None] = asyncio.get_running_loop().create_future()

    async def persister(m: Model) -> None:
        await gate

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)
    sut.set_model(Model("B", 2))
    task = asyncio.ensure_future(sut.approve_async())
    await asyncio.sleep(0)  # let approve reach the persister await
    sut.dispose()
    gate.set_result(None)
    await task  # must not raise


# ---------------------------------------------------------------------------
# Approve error channel (VMX-008)
#
# The approve COMMAND is fire-and-forget, so a persister failure cannot
# propagate to the caller. Previously the task exception was retrieved and
# discarded (swallowed). It must now be surfaced on ``approve_errors``.
# ---------------------------------------------------------------------------


async def test_approve_command_surfaces_persister_error_on_channel() -> None:
    import asyncio

    boom = RuntimeError("persist failed")

    async def persister(m: Model) -> None:
        raise boom

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)
    errors: list[BaseException] = []
    sub = sut.approve_errors.subscribe(errors.append)
    sut.set_model(Model("B", 2))

    sut.approve_command.execute()  # fire-and-forget
    for _ in range(5):
        await asyncio.sleep(0)  # let the scheduled task + done-callback run
        if errors:
            break

    assert errors == [boom], "persister error observed on approve_errors, not swallowed"
    assert sut.is_dirty is True, "a failed persist must not advance the snapshot"
    sub.dispose()


def test_approve_errors_completes_on_dispose() -> None:
    completed: list[bool] = []
    sut = _make()
    sut.approve_errors.subscribe(on_completed=lambda: completed.append(True))

    sut.dispose()
    assert len(completed) == 1, "approve_errors observable completes on dispose"


def test_approve_command_without_running_loop_returns_while_persist_is_pending() -> None:
    import asyncio
    from threading import Event, Thread

    started = Event()
    release = Event()
    finished = Event()
    returned = Event()

    async def persister(model: Model) -> None:
        started.set()
        while not release.is_set():
            await asyncio.sleep(0)
        finished.set()

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)

    def _call() -> None:
        sut.approve_command.execute()
        returned.set()

    caller = Thread(target=_call, daemon=True)
    caller.start()

    try:
        assert wait_event(started), "the persister starts on a background event loop"
        returned_before_release = wait_event(returned)
    finally:
        release.set()
        join_thread(caller)

    assert returned_before_release, "fire-and-forget approval must not await persistence inline"
    assert wait_event(finished)
    sut.dispose()


# ---------------------------------------------------------------------------
# Single-flight approval admission (spec/20 §5.3, ADR-0143) — flavor details
# ---------------------------------------------------------------------------


async def test_approve_command_task_refuses_when_admission_races_past_can_execute() -> None:
    """The command task re-checks admission: an ``execute()`` whose
    ``can_execute()`` passed before another approval was admitted does nothing."""
    import asyncio

    gate: asyncio.Future[None] = asyncio.get_running_loop().create_future()
    entered = asyncio.Event()
    persisted: list[Model] = []

    async def persister(m: Model) -> None:
        persisted.append(m)
        entered.set()
        await gate

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)
    approval = asyncio.create_task(sut.approve_async())
    await asyncio.wait_for(entered.wait(), HANG_GUARD)

    sut._approve_fire_and_forget()  # the task body RelayCommand.execute would run

    assert asyncio.all_tasks() == {asyncio.current_task(), approval}
    gate.set_result(None)
    await asyncio.wait_for(approval, HANG_GUARD)
    assert persisted == [Model("A", 1)]


@pytest.mark.parametrize("notification", ["admission", "settlement", "approved", "errors"])
def test_approval_notifications_are_delivered_without_the_state_lock(notification: str) -> None:
    """Observers of admission and settlement run with no lock held: another
    thread can read the form while one is being notified."""
    import asyncio

    async def persister(m: Model) -> None:
        if notification == "errors":
            raise RuntimeError("persist failed")

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)
    reads: list[bool] = []

    def read_from_another_thread(*_: object) -> None:
        if reads:
            return
        reader = Thread(target=lambda: (sut.model, sut.is_dirty, sut.errors), daemon=True)
        reader.start()
        join_thread(reader)
        reads.append(not reader.is_alive())

    notifications = 0

    def on_can_execute_changed(_: None) -> None:
        nonlocal notifications
        notifications += 1
        if (notification, notifications) in (("admission", 1), ("settlement", 2)):
            read_from_another_thread()

    sut.approve_command.can_execute_changed.subscribe(on_can_execute_changed)
    if notification == "approved":
        sut.on_approved.subscribe(read_from_another_thread)
    observed_errors: list[BaseException] = []
    sut.approve_errors.subscribe(observed_errors.append)
    if notification == "errors":
        sut.approve_errors.subscribe(read_from_another_thread)
        done = Event()
        sut.approve_errors.subscribe(lambda _: done.set())
        sut.approve_command.execute()  # no running loop: background event loop
        assert wait_event(done)
    else:
        asyncio.run(sut.approve_async())

    assert reads == [True]


# ---------------------------------------------------------------------------
# An approval that never starts releases its admission (issue #731, spec/20 §5.3)
# ---------------------------------------------------------------------------


async def test_approve_task_cancelled_before_its_first_step_settles_then_routes() -> None:
    import asyncio

    persisted: list[Model] = []

    async def persister(m: Model) -> None:
        persisted.append(m)

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)
    log: list[str] = []
    sut.approve_command.can_execute_changed.subscribe(
        lambda _: log.append(f"can_execute_changed:{sut.approve_command.can_execute()}")
    )
    sut.approve_errors.subscribe(
        lambda error: log.append(
            f"approve_errors:{type(error).__name__}:{sut.approve_command.can_execute()}"
        )
    )
    before = asyncio.all_tasks()

    sut.approve_command.execute()

    (scheduled,) = asyncio.all_tasks() - before
    scheduled.cancel()
    for _ in range(10):
        await asyncio.sleep(0)

    assert scheduled.cancelled()
    assert persisted == []
    assert sut.approve_command.can_execute() is True
    assert log == [
        "can_execute_changed:False",
        "can_execute_changed:True",
        "approve_errors:CancelledError:True",
    ]

    await sut.approve_async()
    assert persisted == [Model("A", 1)]
    sut.dispose()


async def test_approve_task_cancelled_mid_persist_settles_once() -> None:
    import asyncio

    entered = asyncio.Event()

    async def persister(m: Model) -> None:
        entered.set()
        await asyncio.Event().wait()

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)
    log: list[str] = []
    sut.approve_command.can_execute_changed.subscribe(
        lambda _: log.append(f"can_execute_changed:{sut.approve_command.can_execute()}")
    )
    sut.approve_errors.subscribe(
        lambda error: log.append(
            f"approve_errors:{type(error).__name__}:{sut.approve_command.can_execute()}"
        )
    )
    before = asyncio.all_tasks()

    sut.approve_command.execute()
    (scheduled,) = asyncio.all_tasks() - before
    await asyncio.wait_for(entered.wait(), HANG_GUARD)
    scheduled.cancel()
    for _ in range(10):
        await asyncio.sleep(0)

    assert scheduled.cancelled()
    assert sut.approve_command.can_execute() is True
    assert log == [
        "can_execute_changed:False",
        "can_execute_changed:True",
        "approve_errors:CancelledError:True",
    ]
    sut.dispose()


async def test_approve_with_raising_task_factory_raises_and_releases_the_admission() -> None:
    import asyncio

    persisted: list[Model] = []

    async def persister(m: Model) -> None:
        persisted.append(m)

    sut: FormVM[Model] = FormVM(Model("A", 1), persister)
    log: list[bool] = []
    sut.approve_command.can_execute_changed.subscribe(
        lambda _: log.append(sut.approve_command.can_execute())
    )
    loop = asyncio.get_running_loop()
    original = loop.get_task_factory()

    def factory(*_args: object, **_kwargs: object) -> asyncio.Task[None]:
        raise RuntimeError("task factory failed")

    loop.set_task_factory(factory)  # type: ignore[arg-type]
    try:
        with pytest.raises(RuntimeError, match="task factory failed"):
            sut.approve_command.execute()
    finally:
        loop.set_task_factory(original)

    assert persisted == []
    assert sut.approve_command.can_execute() is True
    assert log == [False, True]
    await sut.approve_async()
    assert persisted == [Model("A", 1)]
    sut.dispose()
