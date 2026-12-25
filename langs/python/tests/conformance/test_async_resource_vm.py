"""ARES-001..022 — AsyncResourceVM conformance (spec chapter 23)."""

from __future__ import annotations

import asyncio
import threading
import time
from collections.abc import Awaitable, Callable

import pytest

from tests.liveness import HANG_GUARD
from vmx import (
    NULL_DISPATCHER,
    AsyncRelayCommand,
    AsyncResourceError,
    AsyncResourceErrorWithValue,
    AsyncResourceIdle,
    AsyncResourceLoading,
    AsyncResourceLoadingWithValue,
    AsyncResourceReady,
    AsyncResourceRetention,
    AsyncResourceState,
    AsyncResourceStatus,
    AsyncResourceVM,
    ConstructionStatus,
    ConstructionStatusChangedMessage,
    Message,
    MessageHub,
    PropertyChangedMessage,
    ViewModelType,
)


async def _flush() -> None:
    await asyncio.sleep(0)
    await asyncio.sleep(0)


async def _wait_until(predicate: Callable[[], bool]) -> None:
    for _ in range(100):
        if predicate():
            return
        await asyncio.sleep(0)
    raise AssertionError("condition did not become true")


def _vm(
    loader: Callable[[], Awaitable[int]],
    *,
    hub: MessageHub[Message] | None = None,
    retention: AsyncResourceRetention = AsyncResourceRetention.DISCARD_PREVIOUS,
    cleanup: Callable[[int], None] | None = None,
) -> AsyncResourceVM[int]:
    return AsyncResourceVM(
        name="resource",
        loader=loader,
        hub=hub or MessageHub(),
        dispatcher=NULL_DISPATCHER,
        retention=retention,
        cleanup_value=cleanup,
    )


@pytest.mark.conformance("ARES-001")
def test_ares_001_initial_state_and_commands() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 1

    hub: MessageHub[Message] = MessageHub()
    state_notifications: list[str] = []
    hub.messages.subscribe(
        lambda message: (
            state_notifications.append(message.property_name)
            if isinstance(message, PropertyChangedMessage) and message.property_name == "state"
            else None
        )
    )
    vm = _vm(loader, hub=hub)

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert not hasattr(vm.state, "value")
    assert not hasattr(vm.state, "error")
    assert calls == 0
    assert state_notifications == []
    assert vm.load_command.can_execute()
    assert not vm.reload_command.can_execute()
    assert not vm.cancel_command.can_execute()


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-002")
async def test_ares_002_success_and_ordinary_notification() -> None:
    hub: MessageHub[Message] = MessageHub()
    result: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    vm = _vm(lambda: result, hub=hub)
    local: list[str] = []
    shared: list[str] = []
    vm.property_changed.subscribe(local.append)
    hub.messages.subscribe(
        lambda message: (
            shared.append(message.property_name)
            if isinstance(message, PropertyChangedMessage) and message.sender is vm
            else None
        )
    )

    load = asyncio.create_task(vm.load())
    await _wait_until(lambda: vm.state.status is AsyncResourceStatus.LOADING)
    assert vm.state.status is AsyncResourceStatus.LOADING
    result.set_result(42)
    await asyncio.wait_for(load, timeout=HANG_GUARD)

    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 42
    assert local == ["state", "state"]
    assert shared == local
    assert not vm.load_command.can_execute()
    assert vm.reload_command.can_execute()
    assert not vm.cancel_command.can_execute()


@pytest.mark.asyncio
async def test_start_notification_failure_runs_the_loader_and_completes_the_load() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 42

    vm = _vm(loader)
    vm.load_command.can_execute_changed.subscribe(
        lambda _: (_ for _ in ()).throw(RuntimeError("observer"))
    )

    with pytest.raises(RuntimeError, match="observer"):
        await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    await _flush()

    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 42
    assert vm._operation is None
    assert calls == 1
    assert not vm.load_command.can_execute()
    assert vm.reload_command.can_execute()
    assert not vm.cancel_command.can_execute()


@pytest.mark.asyncio
async def test_awaited_command_start_notification_failure_does_not_cancel_the_load() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 42

    vm = _vm(loader)

    def observe(_: None) -> None:
        if vm.state.status is AsyncResourceStatus.LOADING:
            raise RuntimeError("start observer")

    vm.load_command.can_execute_changed.subscribe(observe)

    await asyncio.wait_for(vm.load_command.execute_async(), timeout=HANG_GUARD)
    await asyncio.wait_for(_settled(vm), timeout=HANG_GUARD)
    await _flush()

    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 42
    assert vm._operation is None
    assert calls == 1


@pytest.mark.asyncio
async def test_fire_and_forget_start_notification_failure_does_not_cancel_the_load() -> None:
    errors: list[BaseException] = []
    vm = _vm(lambda: asyncio.sleep(0, result=42))

    def observe(_: None) -> None:
        if vm.state.status is AsyncResourceStatus.LOADING:
            raise RuntimeError("start observer")

    vm.load_command.can_execute_changed.subscribe(observe)
    vm.load_command.errors.subscribe(errors.append)

    vm.load_command.execute()
    await asyncio.wait_for(_settled(vm), timeout=HANG_GUARD)
    await _flush()

    assert errors == []
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 42
    assert vm._operation is None


@pytest.mark.asyncio
async def test_completion_notification_failure_keeps_ready_and_notifies_all_commands() -> None:
    result: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    vm = _vm(lambda: result)
    reload_notifications = 0
    cancel_notifications = 0

    def fail_when_ready(_: None) -> None:
        if vm.state.status is AsyncResourceStatus.READY:
            raise RuntimeError("completion observer")

    def observe_reload(_: None) -> None:
        nonlocal reload_notifications
        reload_notifications += 1

    def observe_cancel(_: None) -> None:
        nonlocal cancel_notifications
        cancel_notifications += 1

    vm.load_command.can_execute_changed.subscribe(fail_when_ready)
    vm.reload_command.can_execute_changed.subscribe(observe_reload)
    vm.cancel_command.can_execute_changed.subscribe(observe_cancel)

    load = asyncio.create_task(vm.load())
    await _wait_until(lambda: vm.state.status is AsyncResourceStatus.LOADING)
    result.set_result(42)

    with pytest.raises(RuntimeError, match="completion observer"):
        await asyncio.wait_for(load, timeout=HANG_GUARD)

    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 42
    assert vm._operation is None
    assert reload_notifications == 2
    assert cancel_notifications == 2


@pytest.mark.asyncio
@pytest.mark.parametrize("fire_and_forget", [False, True])
async def test_command_routes_completion_notification_failure_with_ready_state(
    fire_and_forget: bool,
) -> None:
    observed = asyncio.Event()
    errors: list[BaseException] = []
    vm = _vm(lambda: asyncio.sleep(0, result=42))

    def fail_when_ready(_: None) -> None:
        if vm.state.status is AsyncResourceStatus.READY:
            raise RuntimeError("completion observer")

    def on_error(error: BaseException) -> None:
        errors.append(error)
        observed.set()

    vm.load_command.can_execute_changed.subscribe(fail_when_ready)
    vm.load_command.errors.subscribe(on_error)

    if fire_and_forget:
        vm.load_command.execute()
        await asyncio.wait_for(observed.wait(), timeout=HANG_GUARD)
        assert len(errors) == 1
        assert isinstance(errors[0], RuntimeError)
        assert str(errors[0]) == "completion observer"
    else:
        with pytest.raises(RuntimeError, match="completion observer"):
            await asyncio.wait_for(vm.load_command.execute_async(), timeout=HANG_GUARD)
        assert errors == []

    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 42
    assert vm._operation is None


@pytest.mark.asyncio
async def test_external_cancellation_preserves_cancel_and_cleans_late_success() -> None:
    started = asyncio.Event()
    cleaned: list[int] = []
    rollback_failures = 0

    async def loader() -> int:
        started.set()
        try:
            return await asyncio.Future()
        except asyncio.CancelledError:
            await asyncio.sleep(0)
            return 42

    vm = _vm(loader, cleanup=cleaned.append)

    def fail_first_idle_notification(_: None) -> None:
        nonlocal rollback_failures
        if vm.state.status is AsyncResourceStatus.IDLE and rollback_failures == 0:
            rollback_failures += 1
            raise RuntimeError("rollback observer")

    vm.load_command.can_execute_changed.subscribe(fail_first_idle_notification)
    load = asyncio.create_task(vm.load())
    await asyncio.wait_for(started.wait(), timeout=HANG_GUARD)

    load.cancel()
    with pytest.raises(asyncio.CancelledError):
        await asyncio.wait_for(load, timeout=HANG_GUARD)
    await _wait_until(lambda: cleaned == [42])

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert vm._operation is None
    assert rollback_failures == 1
    assert cleaned == [42]


@pytest.mark.asyncio
async def test_command_cancellation_with_rollback_failure_stays_nonthrowing() -> None:
    started = asyncio.Event()
    cleaned: list[int] = []
    errors: list[BaseException] = []
    rollback_failures = 0
    armed = False

    async def loader() -> int:
        started.set()
        try:
            return await asyncio.Future()
        except asyncio.CancelledError:
            await asyncio.sleep(0)
            return 42

    vm = _vm(loader, cleanup=cleaned.append)

    def fail_first_idle_notification(_: None) -> None:
        nonlocal rollback_failures
        if armed and vm.state.status is AsyncResourceStatus.IDLE and rollback_failures == 0:
            rollback_failures += 1
            raise RuntimeError("rollback observer")

    vm.load_command.can_execute_changed.subscribe(fail_first_idle_notification)
    vm.load_command.errors.subscribe(errors.append)
    vm.load_command.execute()
    await asyncio.wait_for(started.wait(), timeout=HANG_GUARD)

    armed = True
    vm.load_command.cancel()
    await _wait_until(lambda: cleaned == [42])
    await _flush()

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert vm._operation is None
    assert rollback_failures == 1
    assert cleaned == [42]
    assert errors == []


@pytest.mark.asyncio
@pytest.mark.parametrize("entry", ["direct", "command"])
async def test_public_cancel_suppresses_rollback_observer_failure(entry: str) -> None:
    started = asyncio.Event()
    cleaned: list[int] = []
    rollback_failures = 0

    async def loader() -> int:
        started.set()
        try:
            return await asyncio.Future()
        except asyncio.CancelledError:
            await asyncio.sleep(0)
            return 42

    vm = _vm(loader, cleanup=cleaned.append)

    def fail_first_idle_notification(_: None) -> None:
        nonlocal rollback_failures
        if vm.state.status is AsyncResourceStatus.IDLE and rollback_failures == 0:
            rollback_failures += 1
            raise RuntimeError("cancel rollback observer")

    vm.load_command.can_execute_changed.subscribe(fail_first_idle_notification)
    load = asyncio.create_task(vm.load())
    await asyncio.wait_for(started.wait(), timeout=HANG_GUARD)

    if entry == "direct":
        vm.cancel()
    else:
        vm.cancel_command.execute()
    await asyncio.wait_for(load, timeout=HANG_GUARD)
    await _wait_until(lambda: cleaned == [42])

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert vm._operation is None
    assert rollback_failures == 1
    assert cleaned == [42]
    assert vm.load_command.can_execute()
    assert not vm.reload_command.can_execute()
    assert not vm.cancel_command.can_execute()


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-003")
async def test_ares_003_failure_is_state_not_command_error() -> None:
    failure = RuntimeError("offline")

    async def loader() -> int:
        raise failure

    vm = _vm(loader)
    command_errors: list[BaseException] = []
    vm.load_command.errors.subscribe(command_errors.append)
    vm.load_command.execute()
    await _wait_until(lambda: vm.state.status is AsyncResourceStatus.ERROR)

    assert vm.state.status is AsyncResourceStatus.ERROR
    assert vm.state.error is failure
    assert not hasattr(vm.state, "value")
    assert command_errors == []
    assert vm.reload_command.can_execute()


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-003")
async def test_ares_003_base_exception_is_captured_as_resource_state() -> None:
    class LoaderFailure(BaseException):
        pass

    failure = LoaderFailure("loader failed")

    async def loader() -> int:
        raise failure

    vm = _vm(loader)

    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)

    assert isinstance(vm.state, AsyncResourceError)
    assert vm.state.error is failure


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-004")
async def test_ares_004_retry_replaces_error() -> None:
    second: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    attempts = 0

    async def loader() -> int:
        nonlocal attempts
        attempts += 1
        if attempts == 1:
            raise RuntimeError("first")
        return await asyncio.shield(second)

    vm = _vm(loader)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.ERROR
    reload_task = asyncio.create_task(vm.reload())
    await _wait_until(lambda: attempts == 2)
    assert vm.state.status is AsyncResourceStatus.LOADING
    assert not hasattr(vm.state, "error")
    second.set_result(7)
    await asyncio.wait_for(reload_task, timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 7
    assert not hasattr(vm.state, "error")


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-005")
async def test_ares_005_cancel_initial_load_to_idle() -> None:
    observed_cancel = False
    started = False

    async def loader() -> int:
        nonlocal observed_cancel, started
        started = True
        try:
            return await asyncio.Future()
        except asyncio.CancelledError:
            observed_cancel = True
            raise

    vm = _vm(loader)
    load = asyncio.create_task(vm.load())
    await _wait_until(lambda: vm.state.status is AsyncResourceStatus.LOADING)
    await _wait_until(lambda: started)
    vm.cancel_command.execute()
    await asyncio.wait_for(load, timeout=HANG_GUARD)

    assert observed_cancel
    assert vm.state.status is AsyncResourceStatus.IDLE
    vm.cancel()
    assert vm.state.status is AsyncResourceStatus.IDLE


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-005")
async def test_ares_005_cancel_command_load_emits_no_command_error() -> None:
    observed_cancel = False
    started = False

    async def loader() -> int:
        nonlocal observed_cancel, started
        started = True
        try:
            return await asyncio.Future()
        except asyncio.CancelledError:
            observed_cancel = True
            raise

    vm = _vm(loader)
    errors = _record_command_errors(vm)
    vm.load_command.execute()
    await _wait_until(lambda: started)
    vm.cancel_command.execute()
    await _wait_until(lambda: observed_cancel)
    await _wait_until(lambda: vm.state.status is AsyncResourceStatus.IDLE)
    for _ in range(10):
        await _flush()

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert not hasattr(vm.state, "error")
    assert errors == []


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-006")
async def test_ares_006_retain_previous_across_cancel_and_failure() -> None:
    second: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    failure = RuntimeError("refresh")
    attempts = 0

    async def loader() -> int:
        nonlocal attempts
        attempts += 1
        if attempts == 1:
            return 3
        if attempts == 2:
            return await asyncio.shield(second)
        raise failure

    cleaned: list[int] = []
    vm = _vm(loader, retention=AsyncResourceRetention.RETAIN_PREVIOUS, cleanup=cleaned.append)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    reload_task = asyncio.create_task(vm.reload())
    await _wait_until(lambda: attempts == 2)
    assert vm.state.status is AsyncResourceStatus.LOADING
    assert isinstance(vm.state, AsyncResourceLoadingWithValue)
    assert vm.state.value == 3
    vm.cancel()
    await asyncio.wait_for(reload_task, timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 3
    assert cleaned == []

    await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.ERROR
    assert vm.state.value == 3
    assert vm.state.error is failure


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-007")
async def test_ares_007_discard_cleans_before_loading() -> None:
    second: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    attempts = 0
    cleaned: list[int] = []

    async def loader() -> int:
        nonlocal attempts
        attempts += 1
        if attempts == 1:
            return 5
        if attempts == 2:
            return await asyncio.shield(second)
        raise RuntimeError("offline")

    vm = _vm(loader, cleanup=cleaned.append)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    cleaned_when_loading: list[list[int]] = []
    vm.property_changed.subscribe(
        lambda name: (
            cleaned_when_loading.append(list(cleaned))
            if name == "state" and vm.state.status is AsyncResourceStatus.LOADING
            else None
        )
    )
    reload_task = asyncio.create_task(vm.reload())
    await _wait_until(lambda: attempts == 2)
    assert cleaned_when_loading == [[5]]
    assert cleaned == [5]
    assert vm.state.status is AsyncResourceStatus.LOADING
    assert not hasattr(vm.state, "value")
    vm.cancel()
    await asyncio.wait_for(reload_task, timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.IDLE
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.ERROR
    assert not hasattr(vm.state, "value")


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-007")
async def test_ares_007_base_exception_cleanup_is_isolated() -> None:
    class CleanupAbort(BaseException):
        pass

    value = 0
    cleaned: list[int] = []

    async def loader() -> int:
        nonlocal value
        value += 1
        return value

    def cleanup(owned: int) -> None:
        cleaned.append(owned)
        raise CleanupAbort("cleanup failed")

    vm = _vm(loader, cleanup=cleanup)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)

    assert cleaned == [1]
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 2


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-008")
@pytest.mark.parametrize("older_first", [True, False], ids=["older-first", "newer-first"])
@pytest.mark.parametrize("newer_fails", [False, True], ids=["newer-success", "newer-failure"])
async def test_ares_008_latest_start_wins(older_first: bool, newer_fails: bool) -> None:
    first: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    second: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    attempts = 0
    cancelled: list[int] = []

    async def loader() -> int:
        nonlocal attempts
        attempts += 1
        attempt = attempts
        target = first if attempt == 1 else second
        try:
            return await asyncio.shield(target)
        except asyncio.CancelledError:
            cancelled.append(attempt)
            return await asyncio.shield(target)

    hub: MessageHub[Message] = MessageHub()
    vm = _vm(loader, hub=hub)
    notifications: list[str] = []
    vm.property_changed.subscribe(lambda name: notifications.append(f"prop:{name}"))
    hub.messages.subscribe(lambda m: notifications.append(f"hub:{type(m).__name__}"))
    for label, command in (
        ("load", vm.load_command),
        ("reload", vm.reload_command),
        ("cancel", vm.cancel_command),
    ):

        def record_can_execute(_: None, label: str = label) -> None:
            notifications.append(f"cmd:{label}")

        command.can_execute_changed.subscribe(record_can_execute)

    older = asyncio.create_task(vm.load())
    await _wait_until(lambda: attempts == 1)
    newer = asyncio.create_task(vm.reload())
    await _wait_until(lambda: attempts == 2)
    # The older loader received cancellation when the newer start was admitted.
    await _wait_until(lambda: 1 in cancelled)
    assert cancelled == [1]
    assert vm.state.status is AsyncResourceStatus.LOADING

    def settle_newer() -> None:
        if newer_fails:
            second.set_exception(RuntimeError("newer failed"))
        else:
            second.set_result(2)

    if older_first:
        before = list(notifications)
        first.set_result(1)
        await asyncio.wait_for(older, timeout=HANG_GUARD)
        await _flush()
        assert notifications == before, "older completion must not notify"
        assert vm.state.status is AsyncResourceStatus.LOADING
        settle_newer()
        await asyncio.wait_for(newer, timeout=HANG_GUARD)
    else:
        settle_newer()
        await asyncio.wait_for(newer, timeout=HANG_GUARD)
        await _flush()
        before = list(notifications)
        first.set_result(1)
        await asyncio.wait_for(older, timeout=HANG_GUARD)
        await _flush()
        assert notifications == before, "older completion must not notify"

    if newer_fails:
        assert vm.state.status is AsyncResourceStatus.ERROR
    else:
        assert vm.state.status is AsyncResourceStatus.READY
        assert vm.state.value == 2


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-009")
@pytest.mark.parametrize("late_failure", [False, True], ids=["success", "failure"])
async def test_ares_009_stale_success_cleanup_without_notification(late_failure: bool) -> None:
    first: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    second: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    attempts = 0
    cleaned: list[int] = []

    async def loader() -> int:
        nonlocal attempts
        attempts += 1
        target = first if attempts == 1 else second
        try:
            return await asyncio.shield(target)
        except asyncio.CancelledError:
            return await asyncio.shield(target)

    vm = _vm(loader, cleanup=cleaned.append)
    changes: list[str] = []
    vm.property_changed.subscribe(changes.append)
    older = asyncio.create_task(vm.load())
    await _wait_until(lambda: attempts == 1)
    newer = asyncio.create_task(vm.reload())
    await _wait_until(lambda: attempts == 2)
    second.set_result(2)
    await asyncio.wait_for(newer, timeout=HANG_GUARD)
    count = len(changes)
    if late_failure:
        first.set_exception(RuntimeError("stale failure"))
    else:
        first.set_result(1)
    await _flush()
    await _flush()

    assert cleaned == ([] if late_failure else [1])
    assert len(changes) == count
    assert isinstance(vm.state, AsyncResourceReady)
    assert vm.state.value == 2
    await asyncio.wait_for(older, timeout=HANG_GUARD)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-010")
@pytest.mark.parametrize("same_value", [False, True])
async def test_ares_010_replacement_and_disposal_cleanup_once(same_value: bool) -> None:
    value = 0
    cleaned: list[int] = []

    async def loader() -> int:
        nonlocal value
        value += 1
        return 1 if same_value else value

    vm = _vm(
        loader,
        retention=AsyncResourceRetention.RETAIN_PREVIOUS,
        cleanup=cleaned.append,
    )
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)
    assert cleaned == [1]
    vm.dispose()
    vm.dispose()
    assert cleaned == [1, 1 if same_value else 2]


class _DisposableValue:
    def __init__(self, n: int) -> None:
        self.n = n
        self.dispose_count = 0

    def dispose(self) -> None:
        self.dispose_count += 1

    def close(self) -> None:
        self.dispose_count += 1

    def __enter__(self) -> _DisposableValue:
        return self

    def __exit__(self, *args: object) -> None:
        self.dispose_count += 1


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-010")
async def test_ares_010_without_cleanup_no_value_is_disposed() -> None:
    produced: list[_DisposableValue] = []

    async def loader() -> _DisposableValue:
        value = _DisposableValue(len(produced) + 1)
        produced.append(value)
        return value

    vm: AsyncResourceVM[_DisposableValue] = AsyncResourceVM(
        name="resource",
        loader=loader,
        hub=MessageHub(),
        dispatcher=NULL_DISPATCHER,
        retention=AsyncResourceRetention.RETAIN_PREVIOUS,
    )
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)
    vm.dispose()
    vm.dispose()

    assert len(produced) == 2
    assert [value.dispose_count for value in produced] == [0, 0], (
        "without cleanup, no value is reflectively or implicitly disposed"
    )


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-011")
async def test_ares_011_dispose_cancels_and_late_completion_is_inert() -> None:
    late: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    cleaned: list[int] = []
    changes: list[str] = []
    calls = 0
    cancellation_observed = False

    async def loader() -> int:
        nonlocal calls, cancellation_observed
        calls += 1
        try:
            return await asyncio.shield(late)
        except asyncio.CancelledError:
            cancellation_observed = True
            return await asyncio.shield(late)

    vm = _vm(loader, cleanup=cleaned.append)
    vm.property_changed.subscribe(changes.append)
    load = asyncio.create_task(vm.load())
    await _wait_until(lambda: calls == 1)
    vm.dispose()
    vm.dispose()
    count = len(changes)
    assert not vm.load_command.can_execute()
    assert not vm.reload_command.can_execute()
    assert not vm.cancel_command.can_execute()
    late.set_result(9)
    await _flush()
    await asyncio.wait_for(load, timeout=HANG_GUARD)
    await asyncio.sleep(0)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)
    vm.cancel()

    assert cleaned == [9]
    assert len(changes) == count
    assert calls == 1
    # ARES-011: the in-flight loader observed cancellation on dispose (parity with
    # the C# suite's token.IsCancellationRequested assertion).
    assert cancellation_observed


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-011")
async def test_ares_011_load_from_disposed_observer_starts_no_loader() -> None:
    calls = 0
    pending: list[asyncio.Task[None]] = []

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return calls

    hub: MessageHub[Message] = MessageHub()
    vm = _vm(loader, hub=hub)

    def load_on_disposed(message: Message) -> None:
        if (
            isinstance(message, ConstructionStatusChangedMessage)
            and message.status is ConstructionStatus.DISPOSED
        ):
            pending.append(asyncio.create_task(vm.load()))

    hub.messages.subscribe(load_on_disposed)
    vm.dispose()

    assert len(pending) == 1
    await asyncio.wait_for(pending[0], timeout=HANG_GUARD)
    await _flush()

    assert calls == 0
    assert vm.state.status is AsyncResourceStatus.IDLE


@pytest.mark.conformance("ARES-011")
def test_ares_011_synchronous_load_from_disposed_observer_starts_no_loader() -> None:
    # ADR-0244: the observer runs inside dispose(), before _on_dispose() sets the
    # disposal flag. asyncio.run drives the load to completion before that flag is
    # set, so only the status check refuses it. No loop is running in this test.
    calls = 0
    cleaned: list[int] = []

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return calls

    hub: MessageHub[Message] = MessageHub()
    vm = _vm(loader, hub=hub, cleanup=cleaned.append)

    def load_on_disposed(message: Message) -> None:
        if (
            isinstance(message, ConstructionStatusChangedMessage)
            and message.status is ConstructionStatus.DISPOSED
        ):
            asyncio.run(vm.load())

    hub.messages.subscribe(load_on_disposed)
    vm.dispose()

    assert calls == 0
    assert vm.state.status is AsyncResourceStatus.IDLE
    assert cleaned == []


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-011")
async def test_ares_011_dispose_cleans_retained_value_after_terminal_observer_error() -> None:
    class ObserverFailure(BaseException):
        pass

    cleaned: list[int] = []

    async def loader() -> int:
        return 7

    vm = _vm(loader, cleanup=cleaned.append)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    vm.load_command.can_execute_changed.subscribe(
        on_completed=lambda: (_ for _ in ()).throw(ObserverFailure())
    )

    with pytest.raises(ObserverFailure):
        vm.dispose()

    assert cleaned == [7]
    assert not vm.load_command.can_execute()
    assert not vm.reload_command.can_execute()
    assert not vm.cancel_command.can_execute()


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-011")
async def test_ares_011_late_base_exception_is_observed_after_disposal() -> None:
    class LoaderAbort(BaseException):
        pass

    release: asyncio.Future[None] = asyncio.get_running_loop().create_future()
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        try:
            await asyncio.shield(release)
        except asyncio.CancelledError:
            await asyncio.shield(release)
        raise LoaderAbort

    loop = asyncio.get_running_loop()
    unhandled: list[dict[str, object]] = []
    previous_handler = loop.get_exception_handler()
    loop.set_exception_handler(lambda _loop, context: unhandled.append(context))
    try:
        vm = _vm(loader)
        intent = asyncio.create_task(vm.load())
        await _wait_until(lambda: calls == 1)
        vm.dispose()
        release.set_result(None)
        await asyncio.wait_for(intent, timeout=HANG_GUARD)
        await _flush()
        assert unhandled == []
    finally:
        loop.set_exception_handler(previous_handler)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-011")
async def test_ares_011_discard_cleanup_cannot_start_loader_after_disposal() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return calls

    vm: AsyncResourceVM[int]

    def cleanup(_value: int) -> None:
        vm.dispose()

    vm = _vm(loader, cleanup=cleanup)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)

    assert calls == 1
    assert vm.status is ConstructionStatus.DISPOSED


# ---------------------------------------------------------------------------
# ARES-012 (ADR-0199): a current loader that ends with its own cancellation
# restores the saved stable state, as cancel does (#334, #1353). Tests await
# explicit events, never timers.
# ---------------------------------------------------------------------------

_CANCEL_SOURCES = ("raises_cancelled_error", "cancels_own_task", "awaited_operation_cancelled")


class _CancellingLoader:
    """Loader queue whose steps either return a value or cancel in a chosen way."""

    def __init__(self, steps: list[int | str]) -> None:
        self._steps = list(steps)
        self.entered = asyncio.Event()
        self.inner: asyncio.Future[int] | None = None

    async def __call__(self) -> int:
        step = self._steps.pop(0)
        if isinstance(step, int):
            return step
        loop = asyncio.get_running_loop()
        if step == "raises_cancelled_error":
            self.entered.set()
            raise asyncio.CancelledError()
        if step == "cancels_own_task":
            task = asyncio.current_task()
            assert task is not None
            task.cancel()
            self.entered.set()
            return await loop.create_future()  # cancellation is delivered here
        assert step == "awaited_operation_cancelled"
        self.inner = loop.create_future()
        self.entered.set()
        return await self.inner

    def trigger(self) -> None:
        """Cancel the separately awaited operation for that source."""
        if self.inner is not None and not self.inner.done():
            self.inner.cancel()


def _assert_commands(vm: AsyncResourceVM[int], *, load: bool, reload: bool) -> None:
    assert vm.load_command.can_execute() is load
    assert vm.reload_command.can_execute() is reload
    assert not vm.cancel_command.can_execute()


def _record_command_errors(vm: AsyncResourceVM[int]) -> list[BaseException]:
    errors: list[BaseException] = []
    vm.load_command.errors.subscribe(errors.append)
    vm.reload_command.errors.subscribe(errors.append)
    return errors


async def _run_intent(vm: AsyncResourceVM[int], loader: _CancellingLoader, intent: str) -> None:
    runners: dict[str, Callable[[], Awaitable[None]]] = {
        "load": vm.load,
        "reload": vm.reload,
        "load_command": vm.load_command.execute_async,
    }
    pending = asyncio.ensure_future(runners[intent]())
    await asyncio.wait_for(loader.entered.wait(), HANG_GUARD)
    loader.trigger()
    await asyncio.wait_for(pending, HANG_GUARD)


@pytest.mark.conformance("ARES-012")
@pytest.mark.parametrize("source", _CANCEL_SOURCES)
@pytest.mark.parametrize("intent", ["load", "load_command"])
async def test_loader_cancellation_settles_initial_load(source: str, intent: str) -> None:
    loader = _CancellingLoader([source])
    vm = _vm(loader)
    changes: list[str] = []
    vm.property_changed.subscribe(changes.append)
    command_errors = _record_command_errors(vm)

    await _run_intent(vm, loader, intent)

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert changes == ["state", "state"]  # Loading, then the rollback
    assert command_errors == []  # cancellation never enters an error channel
    assert not vm.load_command.is_executing
    _assert_commands(vm, load=True, reload=False)


@pytest.mark.conformance("ARES-012")
@pytest.mark.parametrize("source", _CANCEL_SOURCES)
async def test_loader_cancellation_on_discard_reload_settles_idle(source: str) -> None:
    loader = _CancellingLoader([1, source])
    cleaned: list[int] = []
    vm = _vm(loader, cleanup=cleaned.append)
    await vm.load()
    command_errors = _record_command_errors(vm)

    await _run_intent(vm, loader, "reload")

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert cleaned == [1]  # released when the discarding reload started, once
    assert command_errors == []
    _assert_commands(vm, load=True, reload=False)


@pytest.mark.conformance("ARES-012")
@pytest.mark.parametrize("source", _CANCEL_SOURCES)
async def test_loader_cancellation_on_retained_reload_restores_prior_value(source: str) -> None:
    loader = _CancellingLoader([1, source])
    cleaned: list[int] = []
    vm = _vm(loader, retention=AsyncResourceRetention.RETAIN_PREVIOUS, cleanup=cleaned.append)
    await vm.load()
    command_errors = _record_command_errors(vm)

    await _run_intent(vm, loader, "reload")

    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 1
    assert cleaned == []  # the retained value is still owned by the VM
    assert command_errors == []
    _assert_commands(vm, load=False, reload=True)
    vm.dispose()
    assert cleaned == [1]


@pytest.mark.conformance("ARES-013")
async def test_ares_013_cancelled_discard_retry_from_error_restores_error() -> None:
    second: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    attempts = 0
    cleaned: list[int] = []

    async def loader() -> int:
        nonlocal attempts
        attempts += 1
        if attempts == 1:
            raise RuntimeError("offline")
        return await asyncio.shield(second)

    vm = _vm(loader, cleanup=cleaned.append)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.ERROR
    statuses: list[AsyncResourceStatus] = []
    vm.property_changed.subscribe(lambda _name: statuses.append(vm.state.status))
    command_errors = _record_command_errors(vm)
    reload_task = asyncio.create_task(vm.reload_command.execute_async())
    await _wait_until(lambda: attempts == 2)
    assert vm.state.status is AsyncResourceStatus.LOADING
    vm.cancel()
    await asyncio.wait_for(reload_task, timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.ERROR
    assert not hasattr(vm.state, "value")
    assert cleaned == []
    assert AsyncResourceStatus.IDLE not in statuses
    assert statuses and statuses[-1] is AsyncResourceStatus.ERROR
    assert command_errors == []


@pytest.mark.conformance("ARES-012")
async def test_superseded_loader_cancellation_does_not_roll_back_newer_operation() -> None:
    loop = asyncio.get_running_loop()
    older_entered = asyncio.Event()
    older_superseded = asyncio.Event()
    newer_entered = asyncio.Event()
    release_older: asyncio.Future[None] = loop.create_future()
    newer_result: asyncio.Future[int] = loop.create_future()
    older_task: list[asyncio.Task[object]] = []

    async def older_loader() -> int:
        task = asyncio.current_task()
        assert task is not None
        older_task.append(task)
        older_entered.set()
        try:
            await loop.create_future()  # the reload cancels this wait
        except asyncio.CancelledError:
            # The loader keeps running past the supersede, then ends with its
            # own cancellation while the newer operation is current.
            older_superseded.set()
        await release_older
        raise asyncio.CancelledError

    async def newer_loader() -> int:
        newer_entered.set()
        return await newer_result

    loaders = [older_loader, newer_loader]

    async def loader() -> int:
        return await loaders.pop(0)()

    vm = _vm(loader)
    older = asyncio.ensure_future(vm.load())
    await asyncio.wait_for(older_entered.wait(), HANG_GUARD)
    newer = asyncio.ensure_future(vm.reload())
    await asyncio.wait_for(newer_entered.wait(), HANG_GUARD)
    await asyncio.wait_for(older_superseded.wait(), HANG_GUARD)
    await asyncio.wait_for(older, HANG_GUARD)

    notifications: list[str] = []
    vm.property_changed.subscribe(notifications.append)
    for command in (vm.load_command, vm.reload_command, vm.cancel_command):
        command.can_execute_changed.subscribe(lambda _: notifications.append("command"))
    command_errors = _record_command_errors(vm)

    release_older.set_result(None)
    await asyncio.wait_for(asyncio.wait(older_task), HANG_GUARD)
    assert older_task[0].cancelled()

    assert notifications == []
    assert command_errors == []
    stale_status = vm.state.status
    assert stale_status is AsyncResourceStatus.LOADING
    assert vm.cancel_command.can_execute()

    newer_result.set_result(2)
    await asyncio.wait_for(newer, HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 2


async def test_self_cancellation_racing_explicit_cancel_publishes_one_rollback() -> None:
    loader = _CancellingLoader(["cancels_own_task"])
    vm = _vm(loader)
    changes: list[str] = []
    vm.property_changed.subscribe(changes.append)
    pending = asyncio.ensure_future(vm.load())
    await asyncio.wait_for(loader.entered.wait(), HANG_GUARD)

    vm.cancel()  # the loader task has requested its own cancellation but not finished
    await asyncio.wait_for(pending, HANG_GUARD)

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert changes == ["state", "state"]
    _assert_commands(vm, load=True, reload=False)


async def test_self_cancellation_racing_dispose_does_not_revive() -> None:
    loader = _CancellingLoader(["cancels_own_task"])
    vm = _vm(loader)
    changes: list[str] = []
    vm.property_changed.subscribe(changes.append)
    pending = asyncio.ensure_future(vm.load())
    await asyncio.wait_for(loader.entered.wait(), HANG_GUARD)

    vm.dispose()
    changes_at_dispose = len(changes)
    await asyncio.wait_for(pending, HANG_GUARD)

    assert vm.status is ConstructionStatus.DISPOSED
    assert changes[changes_at_dispose:] == []
    assert not vm.load_command.can_execute()
    assert not vm.reload_command.can_execute()


async def test_self_cancellation_racing_stale_success_cleans_it_once() -> None:
    entered = asyncio.Event()
    cleaned_event = asyncio.Event()
    cleaned: list[int] = []

    async def ignores_supersede() -> int:
        entered.set()
        try:
            await asyncio.get_running_loop().create_future()
        except asyncio.CancelledError:
            return 1  # completes successfully after being superseded
        raise AssertionError("unreachable")

    async def cancels_itself() -> int:
        task = asyncio.current_task()
        assert task is not None
        task.cancel()
        return await asyncio.get_running_loop().create_future()

    steps: list[Callable[[], Awaitable[int]]] = [ignores_supersede, cancels_itself]

    def cleanup(value: int) -> None:
        cleaned.append(value)
        cleaned_event.set()

    vm = _vm(lambda: steps.pop(0)(), cleanup=cleanup)
    changes: list[str] = []
    vm.property_changed.subscribe(changes.append)
    older = asyncio.ensure_future(vm.load())
    await asyncio.wait_for(entered.wait(), HANG_GUARD)
    await vm.reload()
    await asyncio.wait_for(older, HANG_GUARD)
    await asyncio.wait_for(cleaned_event.wait(), HANG_GUARD)

    assert cleaned == [1]  # the stale success is cleaned exactly once, never published
    assert vm.state.status is AsyncResourceStatus.IDLE
    assert changes == ["state", "state", "state"]  # Loading, Loading, rollback
    _assert_commands(vm, load=True, reload=False)


async def _settled(vm: AsyncResourceVM[int]) -> None:
    """Wait until the load command's run has finished (admitted runs report executing)."""
    while vm.load_command.is_executing:
        await asyncio.sleep(0.01)


@pytest.mark.conformance("ARES-001")
def test_ares_001_construction_hint() -> None:
    async def loader() -> int:
        return 1

    plain = AsyncResourceVM(
        name="plain", loader=loader, hub=MessageHub(), dispatcher=NULL_DISPATCHER
    )
    hinted = AsyncResourceVM(
        name="hinted", loader=loader, hub=MessageHub(), dispatcher=NULL_DISPATCHER, hint="Orders"
    )

    assert plain.hint == ""
    assert hinted.hint == "Orders"


def _assert_enablement(vm: AsyncResourceVM[int]) -> None:
    status = vm.state.status
    assert vm.load_command.can_execute() is (status is AsyncResourceStatus.IDLE)
    assert vm.reload_command.can_execute() is (status is not AsyncResourceStatus.IDLE)
    assert vm.cancel_command.can_execute() is (status is AsyncResourceStatus.LOADING)


def _record_notifications(vm: AsyncResourceVM[int]) -> list[str]:
    notifications: list[str] = []
    vm.property_changed.subscribe(notifications.append)
    for command in (vm.load_command, vm.reload_command, vm.cancel_command):
        command.can_execute_changed.subscribe(lambda _: notifications.append("can_execute"))
    return notifications


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-014")
async def test_ares_014_refresh_from_idle_starts_one_load() -> None:
    result: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return await asyncio.shield(result)

    vm = _vm(loader)
    refresh = asyncio.create_task(vm.refresh())
    await _wait_until(lambda: calls == 1)
    assert vm.state.status is AsyncResourceStatus.LOADING
    result.set_result(42)
    await asyncio.wait_for(refresh, timeout=HANG_GUARD)

    assert calls == 1
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 42
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-014")
async def test_ares_014_refresh_from_ready_and_error_starts_one_reload_each() -> None:
    attempts = 0

    async def loader() -> int:
        nonlocal attempts
        attempts += 1
        if attempts == 2:
            raise RuntimeError("offline")
        return attempts

    vm = _vm(loader)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 1

    await asyncio.wait_for(vm.refresh(), timeout=HANG_GUARD)
    assert attempts == 2
    assert vm.state.status is AsyncResourceStatus.ERROR
    _assert_enablement(vm)

    await asyncio.wait_for(vm.refresh(), timeout=HANG_GUARD)
    assert attempts == 3
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 3
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-014")
async def test_ares_014_refresh_while_loading_supersedes_the_older_load() -> None:
    loop = asyncio.get_running_loop()
    newer_result: asyncio.Future[int] = loop.create_future()
    calls = 0
    older_cancelled = False

    async def loader() -> int:
        nonlocal calls, older_cancelled
        calls += 1
        if calls == 1:
            try:
                await loop.create_future()
            except asyncio.CancelledError:
                older_cancelled = True
                raise
        return await asyncio.shield(newer_result)

    vm = _vm(loader)
    older = asyncio.create_task(vm.load())
    await _wait_until(lambda: calls == 1)
    refresh = asyncio.create_task(vm.refresh())
    await _wait_until(lambda: older_cancelled)
    assert calls == 2
    assert vm.state.status is AsyncResourceStatus.LOADING
    newer_result.set_result(7)
    await asyncio.wait_for(refresh, timeout=HANG_GUARD)
    await asyncio.wait_for(older, timeout=HANG_GUARD)

    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 7
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-014")
async def test_ares_014_refresh_after_dispose_calls_no_loader_and_publishes_nothing() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 1

    vm = _vm(loader)
    notifications = _record_notifications(vm)
    vm.dispose()
    count = len(notifications)
    await asyncio.wait_for(vm.refresh(), timeout=HANG_GUARD)
    await _flush()

    assert calls == 0
    assert len(notifications) == count
    assert vm.state.status is AsyncResourceStatus.IDLE


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-015")
async def test_ares_015_ensure_loaded_from_idle_starts_one_load() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 11

    vm = _vm(loader)
    await asyncio.wait_for(vm.ensure_loaded(), timeout=HANG_GUARD)

    assert calls == 1
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 11
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-015")
async def test_ares_015_ensure_loaded_from_error_starts_one_retry() -> None:
    attempts = 0

    async def loader() -> int:
        nonlocal attempts
        attempts += 1
        if attempts == 1:
            raise RuntimeError("offline")
        return 12

    vm = _vm(loader)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.ERROR

    await asyncio.wait_for(vm.ensure_loaded(), timeout=HANG_GUARD)

    assert attempts == 2
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 12
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-015")
async def test_ares_015_ensure_loaded_in_ready_starts_nothing_and_notifies_nothing() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 13

    vm = _vm(loader)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    await _flush()
    notifications = _record_notifications(vm)
    await asyncio.wait_for(vm.ensure_loaded(), timeout=HANG_GUARD)
    await _flush()

    assert calls == 1
    assert notifications == []
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 13
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-015")
async def test_ares_015_ensure_loaded_while_loading_starts_nothing_and_does_not_wait() -> None:
    result: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return await asyncio.shield(result)

    vm = _vm(loader)
    load = asyncio.create_task(vm.load())
    await _wait_until(lambda: calls == 1)
    await _flush()
    notifications = _record_notifications(vm)

    await asyncio.wait_for(vm.ensure_loaded(), timeout=HANG_GUARD)

    assert calls == 1
    assert not load.done()
    assert vm.state.status is AsyncResourceStatus.LOADING
    assert notifications == []
    result.set_result(14)
    await asyncio.wait_for(load, timeout=HANG_GUARD)

    assert calls == 1
    assert vm.state.status is AsyncResourceStatus.READY
    assert vm.state.value == 14
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-015")
async def test_ares_015_ensure_loaded_after_dispose_calls_no_loader_and_publishes_nothing() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 1

    vm = _vm(loader)
    notifications = _record_notifications(vm)
    vm.dispose()
    count = len(notifications)
    await asyncio.wait_for(vm.ensure_loaded(), timeout=HANG_GUARD)
    await _flush()

    assert calls == 0
    assert len(notifications) == count
    assert vm.state.status is AsyncResourceStatus.IDLE


_RETENTIONS = [AsyncResourceRetention.DISCARD_PREVIOUS, AsyncResourceRetention.RETAIN_PREVIOUS]
_RETENTION_IDS = ["discard", "retain"]
_IDLE_NOTIFICATIONS = ["state", "can_execute", "can_execute", "can_execute"]


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-016")
@pytest.mark.parametrize("retention", _RETENTIONS, ids=_RETENTION_IDS)
async def test_ares_016_reset_from_ready_publishes_one_idle_state(
    retention: AsyncResourceRetention,
) -> None:
    async def loader() -> int:
        return 1

    vm = _vm(loader, retention=retention)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    notifications = _record_notifications(vm)

    vm.reset()

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert notifications == _IDLE_NOTIFICATIONS
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-016")
@pytest.mark.parametrize("retention", _RETENTIONS, ids=_RETENTION_IDS)
@pytest.mark.parametrize("initial_failure", [False, True], ids=["reload-fails", "load-fails"])
async def test_ares_016_reset_from_error_publishes_one_idle_state(
    retention: AsyncResourceRetention, initial_failure: bool
) -> None:
    calls = 0
    failing_call = 1 if initial_failure else 2

    async def loader() -> int:
        nonlocal calls
        calls += 1
        if calls == failing_call:
            raise RuntimeError("offline")
        return 5

    vm = _vm(loader, retention=retention)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    if not initial_failure:
        await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)
    assert vm.state.status is AsyncResourceStatus.ERROR
    # Only a failed reload under RetainPrevious keeps the previous value.
    keeps_value = retention is AsyncResourceRetention.RETAIN_PREVIOUS and not initial_failure
    assert isinstance(vm.state, AsyncResourceErrorWithValue) is keeps_value
    notifications = _record_notifications(vm)

    vm.reset()

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert notifications == _IDLE_NOTIFICATIONS
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-016")
@pytest.mark.parametrize("retention", _RETENTIONS, ids=_RETENTION_IDS)
async def test_ares_016_reset_from_loading_publishes_one_idle_state(
    retention: AsyncResourceRetention,
) -> None:
    never: asyncio.Future[int] = asyncio.get_running_loop().create_future()
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return await asyncio.shield(never)

    vm = _vm(loader, retention=retention)
    errors = _record_command_errors(vm)
    load = asyncio.create_task(vm.load_command.execute_async())
    await _wait_until(lambda: calls == 1)
    assert vm.state.status is AsyncResourceStatus.LOADING
    notifications = _record_notifications(vm)

    vm.reset()

    assert vm.state.status is AsyncResourceStatus.IDLE
    assert notifications == _IDLE_NOTIFICATIONS
    await asyncio.wait_for(load, timeout=HANG_GUARD)
    assert errors == []
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-016")
async def test_ares_016_reset_from_idle_is_silent_and_calls_no_loader() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 1

    vm = _vm(loader)
    notifications = _record_notifications(vm)

    vm.reset()
    await _flush()

    assert calls == 0
    assert notifications == []
    assert vm.state.status is AsyncResourceStatus.IDLE
    _assert_enablement(vm)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-016")
async def test_ares_016_reset_after_dispose_is_silent_and_calls_no_loader() -> None:
    calls = 0
    cleaned: list[int] = []

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 1

    vm = _vm(loader, cleanup=cleaned.append)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    notifications = _record_notifications(vm)
    vm.dispose()
    count = len(notifications)

    vm.reset()
    await _flush()

    assert calls == 1
    assert len(notifications) == count
    assert cleaned == [1]  # disposal released the value; reset after it releases nothing


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-017")
@pytest.mark.parametrize("retention", _RETENTIONS, ids=_RETENTION_IDS)
async def test_ares_017_reset_releases_a_ready_value_exactly_once(
    retention: AsyncResourceRetention,
) -> None:
    cleaned: list[int] = []

    async def loader() -> int:
        return 1

    vm = _vm(loader, retention=retention, cleanup=cleaned.append)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    assert cleaned == []

    vm.reset()
    vm.reset()

    assert cleaned == [1]
    assert vm.state.status is AsyncResourceStatus.IDLE


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-017")
async def test_ares_017_reset_during_retained_reload_releases_both_values_once() -> None:
    gate: asyncio.Future[None] = asyncio.get_running_loop().create_future()
    calls = 0
    late_returned = False
    cleaned: list[int] = []

    async def loader() -> int:
        nonlocal calls, late_returned
        calls += 1
        if calls == 1:
            return 1
        # Ignores the cancellation the reset sends, then returns the late value.
        while not gate.done():
            try:
                await asyncio.shield(gate)
            except asyncio.CancelledError:
                continue
        late_returned = True
        return 2

    vm = _vm(loader, retention=AsyncResourceRetention.RETAIN_PREVIOUS, cleanup=cleaned.append)
    errors = _record_command_errors(vm)
    try:
        await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
        reload = asyncio.create_task(vm.reload_command.execute_async())
        await _wait_until(lambda: calls == 2)
        assert isinstance(vm.state, AsyncResourceLoadingWithValue)
        notifications = _record_notifications(vm)

        vm.reset()

        assert vm.state.status is AsyncResourceStatus.IDLE
        assert cleaned == [1]
        assert notifications == _IDLE_NOTIFICATIONS
        _assert_enablement(vm)
        await asyncio.wait_for(reload, timeout=HANG_GUARD)
        assert errors == []

        gate.set_result(None)
        await _wait_until(lambda: cleaned == [1, 2])

        assert late_returned
        assert vm.state.status is AsyncResourceStatus.IDLE
        assert notifications.count("state") == 1
    finally:
        # Release the loader on failure too, so a failed test cannot hang event-loop teardown.
        if not gate.done():
            gate.set_result(None)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-021")
async def test_ares_021_reset_whose_cleanup_starts_a_load_publishes_one_state_change() -> None:
    release = threading.Event()
    counter_lock = threading.Lock()
    calls = 0
    state_changes = 0
    load_thread: threading.Thread | None = None

    async def loader() -> int:
        nonlocal calls
        calls += 1
        if calls == 1:
            return 1
        while not release.is_set():
            await asyncio.sleep(0.001)
        return 2

    def count(name: str) -> None:
        nonlocal state_changes
        if name == "state":
            with counter_lock:
                state_changes += 1

    def changes() -> int:
        with counter_lock:
            return state_changes

    def cleanup(value: int) -> None:
        nonlocal load_thread
        if value != 1 or load_thread is not None:
            return
        # The load runs on its own event loop in another thread, and publishes there.
        load_thread = threading.Thread(target=lambda: asyncio.run(vm.load()))
        load_thread.start()
        deadline = time.monotonic() + HANG_GUARD
        while changes() < 1 and time.monotonic() < deadline:
            time.sleep(0.001)

    vm = _vm(loader, cleanup=cleanup)
    try:
        await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
        assert vm.state == AsyncResourceReady(1)
        vm.property_changed.subscribe(count)

        vm.reset()

        assert changes() == 1
        assert vm.state.status is AsyncResourceStatus.LOADING
    finally:
        # Release the loader on failure too, so a failed test cannot leave the thread running.
        release.set()
        if load_thread is not None:
            load_thread.join(HANG_GUARD)
    assert load_thread is not None
    assert not load_thread.is_alive()
    assert vm.state == AsyncResourceReady(2)
    vm.dispose()


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-021")
async def test_ares_021_reset_whose_cleanup_disposes_publishes_nothing_further() -> None:
    state_changes = 0
    changes_at_cleanup_end: int | None = None

    async def loader() -> int:
        return 1

    def count(message: Message) -> None:
        nonlocal state_changes
        if isinstance(message, PropertyChangedMessage) and message.property_name == "state":
            state_changes += 1

    def cleanup(_: int) -> None:
        nonlocal changes_at_cleanup_end
        vm.dispose()
        changes_at_cleanup_end = state_changes

    hub: MessageHub[Message] = MessageHub()
    vm = _vm(loader, hub=hub, cleanup=cleanup)
    await vm.load()
    assert vm.state == AsyncResourceReady(1)
    # The disposal completes property_changed, so only the hub can show a later change.
    hub.messages.subscribe(count)

    vm.reset()

    assert changes_at_cleanup_end is not None
    assert state_changes == changes_at_cleanup_end
    assert vm.status is ConstructionStatus.DISPOSED


def _seeded_vm(
    loader: Callable[[], Awaitable[int]],
    seed: int,
    *,
    hub: MessageHub[Message] | None = None,
    retention: AsyncResourceRetention = AsyncResourceRetention.DISCARD_PREVIOUS,
    cleanup: Callable[[int], None] | None = None,
) -> AsyncResourceVM[int]:
    return AsyncResourceVM(
        name="seeded",
        loader=loader,
        hub=hub or MessageHub(),
        dispatcher=NULL_DISPATCHER,
        retention=retention,
        cleanup_value=cleanup,
        initial_value=seed,
    )


@pytest.mark.conformance("ARES-018")
def test_ares_018_seeded_vm_starts_ready_and_publishes_nothing() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 2

    hub: MessageHub[Message] = MessageHub()
    published: list[Message] = []
    hub.messages.subscribe(published.append)
    vm = _seeded_vm(loader, 1, hub=hub)

    assert published == []
    assert calls == 0
    assert vm.state == AsyncResourceReady(1)
    assert vm.state.status is AsyncResourceStatus.READY
    _assert_commands(vm, load=False, reload=True)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-018")
async def test_ares_018_reload_installs_the_first_new_value() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 2

    vm = _seeded_vm(loader, 1)
    await asyncio.wait_for(vm.load(), timeout=HANG_GUARD)
    assert calls == 0
    assert vm.state == AsyncResourceReady(1)

    await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)

    assert calls == 1
    assert vm.state == AsyncResourceReady(2)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-018")
async def test_ares_018_ensure_loaded_starts_nothing_and_refresh_reloads() -> None:
    calls = 0

    async def loader() -> int:
        nonlocal calls
        calls += 1
        return 2

    vm = _seeded_vm(loader, 1)
    await asyncio.wait_for(vm.ensure_loaded(), timeout=HANG_GUARD)
    assert calls == 0
    assert vm.state == AsyncResourceReady(1)

    await asyncio.wait_for(vm.refresh(), timeout=HANG_GUARD)

    assert calls == 1
    assert vm.state == AsyncResourceReady(2)


@pytest.mark.conformance("ARES-018")
@pytest.mark.parametrize("seed", [None, 0], ids=["none", "zero"])
def test_ares_018_falsy_seed_is_still_a_seed(seed: int | None) -> None:
    calls = 0

    async def loader() -> int | None:
        nonlocal calls
        calls += 1
        return 1

    vm: AsyncResourceVM[int | None] = AsyncResourceVM(
        name="falsy",
        loader=loader,
        hub=MessageHub(),
        dispatcher=NULL_DISPATCHER,
        initial_value=seed,
    )

    assert vm.state == AsyncResourceReady(seed)
    assert calls == 0
    assert not vm.load_command.can_execute()
    assert vm.reload_command.can_execute()
    assert not vm.cancel_command.can_execute()


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-019")
async def test_ares_019_discarded_seed_is_cleaned_once_at_reload_start() -> None:
    cleaned: list[int] = []
    calls = 0
    gate: asyncio.Future[None] = asyncio.get_running_loop().create_future()

    async def loader() -> int:
        nonlocal calls
        calls += 1
        await gate
        return 2

    vm = _seeded_vm(loader, 1, cleanup=cleaned.append)
    reload = asyncio.create_task(vm.reload())
    try:
        await _wait_until(lambda: calls == 1)
        assert isinstance(vm.state, AsyncResourceLoading)
        assert cleaned == [1]

        vm.cancel()
        await asyncio.wait_for(reload, timeout=HANG_GUARD)

        assert vm.state.status is AsyncResourceStatus.IDLE
        assert cleaned == [1]
    finally:
        if not gate.done():
            gate.set_result(None)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-019")
async def test_ares_019_discarded_seed_is_not_cleaned_again_by_a_newer_value() -> None:
    cleaned: list[int] = []

    async def loader() -> int:
        return 2

    vm = _seeded_vm(loader, 1, cleanup=cleaned.append)
    await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)
    assert vm.state == AsyncResourceReady(2)
    assert cleaned == [1]

    vm.reset()

    assert cleaned == [1, 2]


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-019")
async def test_ares_019_retained_seed_survives_cancel_and_is_cleaned_once() -> None:
    cleaned: list[int] = []
    calls = 0
    gate: asyncio.Future[None] = asyncio.get_running_loop().create_future()

    async def loader() -> int:
        nonlocal calls
        calls += 1
        if calls == 1:
            await gate
        return 2

    vm = _seeded_vm(
        loader, 1, retention=AsyncResourceRetention.RETAIN_PREVIOUS, cleanup=cleaned.append
    )
    reload = asyncio.create_task(vm.reload())
    try:
        await _wait_until(lambda: calls == 1)
        assert isinstance(vm.state, AsyncResourceLoadingWithValue)
        assert vm.state.value == 1

        vm.cancel()
        await asyncio.wait_for(reload, timeout=HANG_GUARD)

        assert vm.state == AsyncResourceReady(1)
        assert cleaned == []

        await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)

        assert vm.state == AsyncResourceReady(2)
        assert cleaned == [1]
    finally:
        if not gate.done():
            gate.set_result(None)


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-019")
async def test_ares_019_retained_seed_is_kept_by_a_failed_reload_and_cleaned_by_reset() -> None:
    cleaned: list[int] = []

    async def loader() -> int:
        raise RuntimeError("load failed")

    vm = _seeded_vm(
        loader, 1, retention=AsyncResourceRetention.RETAIN_PREVIOUS, cleanup=cleaned.append
    )
    await asyncio.wait_for(vm.reload(), timeout=HANG_GUARD)

    assert isinstance(vm.state, AsyncResourceErrorWithValue)
    assert vm.state.value == 1
    assert cleaned == []

    vm.reset()

    assert cleaned == [1]
    assert vm.state.status is AsyncResourceStatus.IDLE


@pytest.mark.conformance("ARES-019")
@pytest.mark.parametrize("retention", _RETENTIONS, ids=_RETENTION_IDS)
def test_ares_019_reset_releases_the_seed_exactly_once(retention: AsyncResourceRetention) -> None:
    cleaned: list[int] = []

    async def loader() -> int:
        return 2

    vm = _seeded_vm(loader, 1, retention=retention, cleanup=cleaned.append)
    vm.reset()
    vm.reset()

    assert cleaned == [1]
    assert vm.state.status is AsyncResourceStatus.IDLE


@pytest.mark.conformance("ARES-019")
@pytest.mark.parametrize("retention", _RETENTIONS, ids=_RETENTION_IDS)
def test_ares_019_disposal_cleans_the_seed_exactly_once(retention: AsyncResourceRetention) -> None:
    cleaned: list[int] = []

    async def loader() -> int:
        return 2

    vm = _seeded_vm(loader, 1, retention=retention, cleanup=cleaned.append)
    vm.dispose()
    vm.dispose()

    assert cleaned == [1]


@pytest.mark.asyncio
@pytest.mark.conformance("ARES-019")
async def test_ares_019_disposal_during_a_retained_reload_cleans_the_seed_once() -> None:
    cleaned: list[int] = []
    calls = 0
    gate: asyncio.Future[None] = asyncio.get_running_loop().create_future()

    async def loader() -> int:
        nonlocal calls
        calls += 1
        await gate
        return 2

    vm = _seeded_vm(
        loader, 1, retention=AsyncResourceRetention.RETAIN_PREVIOUS, cleanup=cleaned.append
    )
    reload = asyncio.create_task(vm.reload())
    try:
        await _wait_until(lambda: calls == 1)
        assert isinstance(vm.state, AsyncResourceLoadingWithValue)

        vm.dispose()
        await asyncio.wait_for(reload, timeout=HANG_GUARD)

        assert cleaned == [1]
    finally:
        if not gate.done():
            gate.set_result(None)


@pytest.mark.conformance("ARES-019")
def test_ares_019_failed_construction_does_not_clean_the_seed(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    cleaned: list[int] = []

    def failing_builder() -> None:
        raise RuntimeError("construction failed")

    async def loader() -> int:
        return 2

    monkeypatch.setattr(AsyncRelayCommand, "builder", staticmethod(failing_builder))

    with pytest.raises(RuntimeError, match="construction failed"):
        _seeded_vm(loader, 1, cleanup=cleaned.append)

    assert cleaned == []


@pytest.mark.conformance("ARES-020")
def test_ares_020_value_or_follows_the_state_shape() -> None:
    failure = RuntimeError("offline")
    states: list[tuple[AsyncResourceState[str | None], str | None]] = [
        (AsyncResourceIdle(), "fallback"),
        (AsyncResourceLoading(), "fallback"),
        (AsyncResourceLoadingWithValue("kept"), "kept"),
        (AsyncResourceReady("ready"), "ready"),
        (AsyncResourceReady(None), None),
        (AsyncResourceError(failure), "fallback"),
        (AsyncResourceErrorWithValue("kept", failure), "kept"),
        (AsyncResourceErrorWithValue(None, failure), None),
    ]
    for state, expected in states:
        assert state.value_or("fallback") == expected, state


@pytest.mark.conformance("ARES-022")
def test_ares_022_reports_the_component_type() -> None:
    async def loader() -> int:
        return 1

    with _vm(loader) as vm:
        assert vm.type is ViewModelType.COMPONENT
