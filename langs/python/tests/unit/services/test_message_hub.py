"""Unit tests for MessageHub.

Covers:
- send() delivers to current subscribers (HUB-001)
- late subscribers do not see prior messages (HUB-002)
- single-producer FIFO order (HUB-003)
- subscriber exception isolated — hub continues for other subs (HUB-007)
"""

from __future__ import annotations

import subprocess
import sys
from threading import Event, Thread, get_ident

import pytest
from reactivex.abc import DisposableBase

from tests.liveness import join_thread, wait_event
from vmx.collections.serviced_observable_collection import ServicedObservableCollection
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub, MessageHubProto

# One more message than the development drain bound (10,000), so the batch is
# finite and valid, and a bound that applied would truncate it.
_FINITE_BATCH = 10_001

_DEV_MODE_CYCLE_SCRIPT = """
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub

hub = MessageHub()
hub.messages.subscribe(lambda message: hub.send(message))
hub.send(PropertyChangedMessage.create(object(), "vm", "cycle"))
"""

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _make_msg(name: str) -> PropertyChangedMessage[object]:
    sentinel = object()
    return PropertyChangedMessage.create(sentinel, "vm", name)


# ---------------------------------------------------------------------------
# Tests
# ---------------------------------------------------------------------------


def test_send_delivers_to_current_subscriber() -> None:
    """HUB-001: Send delivers the message to an active subscriber."""
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    received: list[PropertyChangedMessage[object]] = []
    hub.messages.subscribe(received.append)  # type: ignore[arg-type]

    msg = _make_msg("X")
    hub.send(msg)

    assert received == [msg]
    hub.dispose()


def test_late_subscriber_does_not_see_prior_messages() -> None:
    """HUB-002: A subscriber that subscribes after a Send does not receive that message."""
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    msg_a = _make_msg("A")
    msg_b = _make_msg("B")

    hub.send(msg_a)  # sent before any subscriber

    received: list[PropertyChangedMessage[object]] = []
    hub.messages.subscribe(received.append)  # type: ignore[arg-type]

    hub.send(msg_b)  # sent after subscription

    assert received == [msg_b], f"expected only [B], got {received}"
    hub.dispose()


def test_single_producer_fifo_order() -> None:
    """HUB-003: Messages from a single producer are observed in send order."""
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    msgs = [_make_msg(c) for c in ["A", "B", "C"]]
    received: list[PropertyChangedMessage[object]] = []
    hub.messages.subscribe(received.append)  # type: ignore[arg-type]

    for m in msgs:
        hub.send(m)

    assert [r.property_name for r in received] == ["A", "B", "C"]
    hub.dispose()


def test_subscriber_exception_isolated() -> None:
    """HUB-007: A raising subscriber does not break the hub or other subscribers."""
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()

    def bad_handler(m: object) -> None:
        raise RuntimeError("subscriber boom")

    good_received: list[object] = []
    hub.messages.subscribe(bad_handler)
    hub.messages.subscribe(good_received.append)

    msg1 = _make_msg("M1")
    msg2 = _make_msg("M2")
    hub.send(msg1)
    hub.send(msg2)

    # The good subscriber must receive both messages and no exception propagated.
    assert len(good_received) == 2
    hub.dispose()


def test_messages_returns_one_cached_observable() -> None:
    """The hub's ``messages`` stream is one observable, not a new one per read."""
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    assert hub.messages is hub.messages
    hub.dispose()


def test_subscriber_added_during_delivery_gets_only_the_next_message() -> None:
    """HUB-002: A subscriber added while a message is delivered misses that message."""
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    first = _make_msg("FIRST")
    second = _make_msg("SECOND")
    late_received: list[object] = []

    def subscribe_late(message: object) -> None:
        if message is first:
            hub.messages.subscribe(late_received.append)

    hub.messages.subscribe(subscribe_late)
    hub.send(first)
    hub.send(second)

    assert late_received == [second]
    hub.dispose()


def test_subscriber_detached_by_an_earlier_handler_is_skipped_for_that_message() -> None:
    """A subscriber disposed by an earlier handler of the same message gets no delivery."""
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    subscriptions: list[DisposableBase] = []
    later_received: list[object] = []

    def detach_later(_: object) -> None:
        subscriptions[0].dispose()

    hub.messages.subscribe(detach_later)
    subscriptions.append(hub.messages.subscribe(later_received.append))
    hub.send(_make_msg("M1"))

    assert later_received == []
    hub.dispose()


def test_subscription_after_dispose_completes_only() -> None:
    """ADR-0310: a subscription made after dispose completes only and does not raise."""
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    hub.dispose()
    seen: list[str] = []

    hub.messages.subscribe(
        on_next=lambda _: seen.append("next"),
        on_error=lambda _: seen.append("error"),
        on_completed=lambda: seen.append("completed"),
    )

    assert seen == ["completed"]


def test_message_hub_satisfies_proto() -> None:
    """MessageHub is structurally compatible with MessageHubProto."""
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    assert isinstance(hub, MessageHubProto)
    hub.dispose()


def test_concurrent_producer_waits_for_batch_and_delivers_on_own_thread() -> None:
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    batch_entered = Event()
    release_batch = Event()
    send_started = Event()
    send_finished = Event()
    producer_thread: list[int] = []
    delivery_thread: list[int] = []
    hub.messages.subscribe(lambda _: delivery_thread.append(get_ident()))

    def hold_batch() -> None:
        with hub.batch():
            batch_entered.set()
            assert wait_event(release_batch)

    def send() -> None:
        producer_thread.append(get_ident())
        send_started.set()
        hub.send(_make_msg("concurrent"))
        send_finished.set()

    batch_worker = Thread(target=hold_batch)
    batch_worker.start()
    assert wait_event(batch_entered)
    send_worker = Thread(target=send)
    send_worker.start()
    assert wait_event(send_started)
    try:
        assert not send_finished.wait(0.05)
    finally:
        release_batch.set()
        join_thread(batch_worker)
        join_thread(send_worker)

    assert send_finished.is_set()
    assert delivery_thread == producer_thread


def test_concurrent_producer_waits_for_active_drain_and_delivers_on_own_thread() -> None:
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    drain_entered = Event()
    release_drain = Event()
    send_started = Event()
    send_finished = Event()
    producer_thread: list[int] = []
    delivery_thread: list[int] = []

    def observe(message: PropertyChangedMessage[object]) -> None:
        if message.property_name == "blocker":
            drain_entered.set()
            assert wait_event(release_drain)
        elif message.property_name == "concurrent":
            delivery_thread.append(get_ident())

    hub.messages.subscribe(observe)  # type: ignore[arg-type]
    drainer = Thread(target=lambda: hub.send(_make_msg("blocker")))
    drainer.start()
    assert wait_event(drain_entered)

    def send() -> None:
        producer_thread.append(get_ident())
        send_started.set()
        hub.send(_make_msg("concurrent"))
        send_finished.set()

    producer = Thread(target=send)
    producer.start()
    assert wait_event(send_started)
    try:
        assert not send_finished.wait(0.05)
    finally:
        release_drain.set()
        join_thread(drainer)
        join_thread(producer)

    assert send_finished.is_set()
    assert delivery_thread == producer_thread


def test_concurrent_dispose_waits_for_active_delivery_before_completion() -> None:
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    delivery_entered = Event()
    release_delivery = Event()
    dispose_started = Event()
    dispose_finished = Event()
    trace: list[str] = []

    def receive(_: object) -> None:
        trace.append("message:start")
        delivery_entered.set()
        assert wait_event(release_delivery)
        trace.append("message:end")

    hub.messages.subscribe(receive, on_completed=lambda: trace.append("completed"))
    sender = Thread(target=lambda: hub.send(_make_msg("blocking")))
    sender.start()
    assert wait_event(delivery_entered)

    def dispose() -> None:
        dispose_started.set()
        hub.dispose()
        dispose_finished.set()

    disposer = Thread(target=dispose)
    disposer.start()
    assert wait_event(dispose_started)
    try:
        assert not dispose_finished.wait(0.05)
        assert trace == ["message:start"]
    finally:
        release_delivery.set()
        join_thread(sender)
        join_thread(disposer)

    assert not sender.is_alive()
    assert not disposer.is_alive()
    assert trace == ["message:start", "message:end", "completed"]


def test_reentrant_dispose_completes_after_in_flight_message_reaches_subscribers() -> None:
    hub: MessageHub[PropertyChangedMessage[object]] = MessageHub()
    trace: list[str] = []

    def first(_: object) -> None:
        trace.append("first:start")
        hub.dispose()
        trace.append("first:end")

    hub.messages.subscribe(first, on_completed=lambda: trace.append("first:completed"))
    hub.messages.subscribe(
        lambda _: trace.append("second:message"),
        on_completed=lambda: trace.append("second:completed"),
    )

    hub.send(_make_msg("dispose"))

    assert trace == [
        "first:start",
        "first:end",
        "second:message",
        "first:completed",
        "second:completed",
    ]


def _count_serviced_batch_deliveries(hub: MessageHub) -> int:
    """Send one transaction of ``_FINITE_BATCH`` collection appends; count deliveries."""
    delivered = 0

    def count(_: object) -> None:
        nonlocal delivered
        delivered += 1

    hub.messages.subscribe(count)
    rows: ServicedObservableCollection[int] = ServicedObservableCollection(hub)
    with hub.batch():
        for index in range(_FINITE_BATCH):
            rows.append(index)
    return delivered


def test_default_hub_does_not_bound_a_finite_drain() -> None:
    if sys.flags.dev_mode:
        pytest.skip("python -X dev enables the development drain bound by default")

    assert _count_serviced_batch_deliveries(MessageHub()) == _FINITE_BATCH


def test_disabled_diagnostics_do_not_bound_a_finite_drain() -> None:
    hub = MessageHub(development_diagnostics=False)

    assert _count_serviced_batch_deliveries(hub) == _FINITE_BATCH


def test_python_dev_mode_enables_the_bound_for_a_default_hub() -> None:
    # The default is the development-mode flag, so a child process under -X dev
    # bounds the cycle and reports it; a run without -X dev does not (see above).
    result = subprocess.run(
        [sys.executable, "-X", "dev", "-c", _DEV_MODE_CYCLE_SCRIPT],
        capture_output=True,
        text=True,
        check=False,
        timeout=60,
    )

    assert result.returncode != 0
    assert "possible publish cycle involving: PropertyChangedMessage" in result.stderr


# ---------------------------------------------------------------------------
# A failing completion handler does not stop the others (spec/03 §3.6, #2736)
# ---------------------------------------------------------------------------


def _failing_completion() -> None:
    raise RuntimeError("completion handler failed")


def test_a_failing_raw_completion_still_completes_every_later_subscriber(
    caplog: pytest.LogCaptureFixture,
) -> None:
    hub = MessageHub()
    completed: list[str] = []
    hub.messages.subscribe(on_completed=_failing_completion)
    hub.messages.subscribe(on_completed=lambda: completed.append("raw later"))
    hub.messages_from(object()).subscribe(on_completed=lambda: completed.append("keyed later"))

    hub.dispose()

    assert sorted(completed) == ["keyed later", "raw later"]
    assert any(getattr(r, "vmx_channel", None) == "MessageHub.messages" for r in caplog.records)


def test_a_failing_keyed_completion_still_completes_every_later_subscriber(
    caplog: pytest.LogCaptureFixture,
) -> None:
    hub = MessageHub()
    completed: list[str] = []
    hub.messages_from(object()).subscribe(on_completed=_failing_completion)
    hub.messages_from(object()).subscribe(on_completed=lambda: completed.append("keyed later"))
    hub.messages.subscribe(on_completed=lambda: completed.append("raw later"))

    hub.dispose()

    assert sorted(completed) == ["keyed later", "raw later"]
    assert any(getattr(r, "vmx_channel", None) == "MessageHub.messages" for r in caplog.records)
