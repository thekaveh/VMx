"""Stream-fed subscriber failures log a stable ``vmx_channel`` attribute (ADR-0279, #1636).

Each stream-fed site logs at ``ERROR`` with ``exc_info`` on a logger under ``vmx``,
carrying the channel name from ADR-0279. The recipe region below is copied into the
Python docs page (docs/content/flavors/python.md, section 7.3.8).
"""

from __future__ import annotations

import asyncio
import io
import logging
from datetime import timedelta

import pytest
from reactivex import operators as ops
from reactivex.subject import BehaviorSubject, Subject
from reactivex.testing import TestScheduler

from tests.conformance.test_async_resource_vm import _vm as resource_vm
from tests.conformance.test_form_031_to_034_approval_admission import GatedPersister, Model
from tests.conformance.test_hub import _fresh_hub, _make_msg
from tests.liveness import HANG_GUARD
from vmx import AsyncResourceStatus, DelayedTask
from vmx.capabilities import ExpandableState, SearchableState
from vmx.commands import AsyncRelayCommand, RelayCommand
from vmx.dialogs import ModalVM
from vmx.forms import FormVM
from vmx.notifications import Notification, NotificationHub, NotificationType, NotificationVM
from vmx.properties import from_one


def _assert_logged(caplog: pytest.LogCaptureFixture, channel: str) -> None:
    records = [r for r in caplog.records if getattr(r, "vmx_channel", None) == channel]
    assert records, f"no record carries vmx_channel {channel!r}"
    record = records[0]
    assert record.name.startswith("vmx."), record.name
    assert record.levelno == logging.ERROR
    assert record.exc_info is not None


def _raise_runtime(_: object) -> None:
    raise RuntimeError("subscriber explodes")


def test_hub_messages_failure_logs_channel(caplog: pytest.LogCaptureFixture) -> None:
    hub = _fresh_hub()
    hub.messages.subscribe(_raise_runtime)
    with caplog.at_level(logging.ERROR):
        hub.send(_make_msg("M1"))
    _assert_logged(caplog, "MessageHub.messages")
    hub.dispose()


def test_derived_property_value_changed_failure_logs_channel(
    caplog: pytest.LogCaptureFixture,
) -> None:
    source: BehaviorSubject[int] = BehaviorSubject(0)
    dp = from_one(source, lambda x: x * 10)
    with caplog.at_level(logging.ERROR):
        dp.value_changed.subscribe(_raise_runtime)
        source.on_next(1)
    _assert_logged(caplog, "DerivedProperty.value_changed")


def test_derived_property_values_failure_logs_channel(caplog: pytest.LogCaptureFixture) -> None:
    dp = from_one(BehaviorSubject(0), lambda x: x * 10)
    with caplog.at_level(logging.ERROR):
        dp.values.subscribe(_raise_runtime)
    _assert_logged(caplog, "DerivedProperty.values")


def test_derived_property_transform_failure_logs_channel(caplog: pytest.LogCaptureFixture) -> None:
    source: Subject[int] = Subject()
    from_one(source, _raise_runtime)
    with caplog.at_level(logging.ERROR):
        source.on_next(1)
    _assert_logged(caplog, "DerivedProperty.transform")


def test_derived_property_source_failure_logs_channel(caplog: pytest.LogCaptureFixture) -> None:
    source: Subject[int] = Subject()
    from_one(source, lambda x: x)
    with caplog.at_level(logging.ERROR):
        source.on_error(RuntimeError("source explodes"))
    _assert_logged(caplog, "DerivedProperty.source")


def test_searchable_state_filtered_failure_logs_channel(caplog: pytest.LogCaptureFixture) -> None:
    state = SearchableState(
        items=lambda: ["apple", "banana"],
        predicate=lambda item, term: term in item,
        debounce_seconds=0,
    )
    with caplog.at_level(logging.ERROR):
        state.filtered.subscribe(_raise_runtime)
        state.search_term = "an"
        state.search()
    _assert_logged(caplog, "SearchableState.filtered")


def test_searchable_state_predicate_failure_logs_channel(caplog: pytest.LogCaptureFixture) -> None:
    def predicate(item: str, term: str) -> bool:
        if term == "boom":
            raise RuntimeError("predicate explodes")
        return term in item

    state = SearchableState(
        items=lambda: ["apple", "banana"], predicate=predicate, debounce_seconds=0
    )
    with caplog.at_level(logging.ERROR):
        state.search_term = "boom"
        state.search()
    _assert_logged(caplog, "SearchableState.filter")


def test_relay_command_trigger_failure_logs_channel(caplog: pytest.LogCaptureFixture) -> None:
    subject: Subject[int] = Subject()
    cmd = RelayCommand.builder().triggers(subject.pipe(ops.map(lambda _: None))).build()
    cmd.can_execute_changed.subscribe(lambda _: _raise_runtime(None))
    with caplog.at_level(logging.ERROR):
        subject.on_next(1)
    _assert_logged(caplog, "RelayCommand.can_execute_changed")


def test_async_relay_command_trigger_failure_logs_channel(
    caplog: pytest.LogCaptureFixture,
) -> None:
    subject: Subject[int] = Subject()
    cmd = AsyncRelayCommand.builder().triggers(subject.pipe(ops.map(lambda _: None))).build()
    cmd.can_execute_changed.subscribe(lambda _: _raise_runtime(None))
    with caplog.at_level(logging.ERROR):
        subject.on_next(1)
    _assert_logged(caplog, "AsyncRelayCommand.can_execute_changed")


@pytest.mark.asyncio
async def test_async_relay_command_execution_start_failure_logs_channel(
    caplog: pytest.LogCaptureFixture,
) -> None:
    async def task() -> None:
        return None

    failures = [RuntimeError("start observer")]

    def fail_once(_: object) -> None:
        if failures:
            raise failures.pop()

    cmd = AsyncRelayCommand.builder().task(task).build()
    cmd.can_execute_changed.subscribe(fail_once)
    with caplog.at_level(logging.ERROR):
        await asyncio.wait_for(cmd.execute_async(), timeout=HANG_GUARD)
    _assert_logged(caplog, "AsyncRelayCommand.execution_start")


@pytest.mark.asyncio
async def test_async_resource_loading_failure_logs_channel(
    caplog: pytest.LogCaptureFixture,
) -> None:
    async def loader() -> int:
        return 42

    vm = resource_vm(loader)

    def fail_while_loading(_: None) -> None:
        if vm.state.status is AsyncResourceStatus.LOADING:
            raise RuntimeError("observer")

    vm.load_command.can_execute_changed.subscribe(fail_while_loading)
    with caplog.at_level(logging.ERROR):
        await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    _assert_logged(caplog, "AsyncResourceVM.loading")


@pytest.mark.asyncio
async def test_form_approval_admission_failure_logs_channel(
    caplog: pytest.LogCaptureFixture,
) -> None:
    persister = GatedPersister()
    form = FormVM(Model("initial"), persister)
    failures = [RuntimeError("admission observer")]

    def fail_once(_: None) -> None:
        if failures:
            raise failures.pop()

    form.approve_command.can_execute_changed.subscribe(fail_once)
    with caplog.at_level(logging.ERROR):
        approval = asyncio.create_task(form.approve_async())
        await persister.wait_entered(1)
        persister.release(0)
        await asyncio.wait_for(approval, timeout=HANG_GUARD)
    _assert_logged(caplog, "FormVM.approve_admission")


def test_delayed_task_action_failure_logs_channel(caplog: pytest.LogCaptureFixture) -> None:
    scheduler = TestScheduler()
    task = DelayedTask(scheduler)

    def fail() -> None:
        raise RuntimeError("boom")

    task.schedule(10, fail)
    with caplog.at_level(logging.ERROR):
        scheduler.advance_by(11)
    _assert_logged(caplog, "DelayedTask.action")


@pytest.mark.asyncio
async def test_notification_decay_tick_failure_logs_channel(
    caplog: pytest.LogCaptureFixture,
) -> None:
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "decaying")
    hub.post(notification)
    sut = NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
        tick_interval=timedelta(seconds=1),
    )

    def fail_on_remaining_time(name: str) -> None:
        if name == "remaining_time":
            raise RuntimeError("remaining time handler")

    sut.property_changed.subscribe(on_next=fail_on_remaining_time)
    with caplog.at_level(logging.ERROR):
        scheduler.advance_by(timedelta(seconds=2))
    _assert_logged(caplog, "NotificationVM.decay_tick")


@pytest.mark.asyncio
async def test_notification_auto_dismiss_failure_logs_channel(
    caplog: pytest.LogCaptureFixture,
) -> None:
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "expiring")
    hub.post(notification)
    sut = NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
    )

    def fail_when_empty(snapshot: list[Notification]) -> None:
        if not snapshot:
            raise RuntimeError("pending subscriber fails when the list is empty")

    hub.pending.subscribe(on_next=fail_when_empty)
    with caplog.at_level(logging.ERROR):
        scheduler.advance_by(10)
    _assert_logged(caplog, "NotificationVM.auto_dismiss")
    assert sut.is_resolved


def test_modal_dismissed_failure_logs_channel(caplog: pytest.LogCaptureFixture) -> None:
    modal: ModalVM[int] = ModalVM(0)
    modal.dismissed.subscribe(_raise_runtime)
    with caplog.at_level(logging.ERROR):
        modal.dismiss(1)
    _assert_logged(caplog, "ModalVM.dismissed")


def test_expandable_state_changed_failure_logs_channel(
    caplog: pytest.LogCaptureFixture,
) -> None:
    state = ExpandableState()
    state.is_expanded_changed.subscribe(_raise_runtime)
    with caplog.at_level(logging.ERROR):
        state.expand()
    _assert_logged(caplog, "ExpandableState.is_expanded_changed")
    state.dispose()


def test_recipe_filter_redacts_the_message_and_keeps_the_channel() -> None:
    stream = io.StringIO()
    handler = logging.StreamHandler(stream)
    vmx_logger = logging.getLogger("vmx")
    vmx_logger.addHandler(handler)
    try:
        # docs-snippet:start vmx-failure-redaction
        class RedactVmxFailures(logging.Filter):
            def filter(self, record: logging.LogRecord) -> bool:
                channel = getattr(record, "vmx_channel", None)
                if channel is not None:
                    error = record.exc_info[1] if record.exc_info else None
                    record.msg, record.args = (
                        "%s subscriber failed: %s",
                        (channel, type(error).__name__),
                    )
                    record.exc_info = record.exc_text = None
                return True

        handler.addFilter(RedactVmxFailures())  # a handler filter also sees vmx.* child loggers
        # docs-snippet:end vmx-failure-redaction

        hub = _fresh_hub()
        hub.messages.subscribe(_raise_runtime)
        hub.send(_make_msg("M1"))
        scheduler = TestScheduler()
        task = DelayedTask(scheduler)

        def secret_failure() -> None:
            raise RuntimeError("secret user data")

        task.schedule(1, secret_failure)
        scheduler.advance_by(2)
    finally:
        vmx_logger.removeHandler(handler)

    output = stream.getvalue()
    assert "MessageHub.messages subscriber failed: RuntimeError" in output
    assert "DelayedTask.action subscriber failed: RuntimeError" in output
    assert "subscriber explodes" not in output
    assert "secret user data" not in output
    assert "Traceback" not in output
