"""Disposal during propagation, and reads of disposed view-models (phase 6, R9.5, R13.3, R17).

Ports ``attack-r1-dispose.test.ts`` and ``attack-r2-dispose.test.ts``. D1, D3,
DD1 and DD2 are in ``test_dispose.py``.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.member_support import take
from tests.unit.reactive.native_support import Legacy, Trigger, on_trigger, probe
from tests.unit.reactive.reaction_support import Host, stream_fed
from tests.unit.reactive.vm_support import Source, hub_names, services
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub

pytestmark = pytest.mark.usefixtures("native_tracking")

DISPOSED = ConstructionStatus.DISPOSED


def on_name(hub: MessageHub, sender: object, name: str, action: Callable[[], object]) -> None:
    """Run *action* from a hub observer of ``sender.name``."""

    def observe(message: object) -> None:
        if (
            isinstance(message, PropertyChangedMessage)
            and message.sender is sender
            and message.property_name == name
        ):
            action()

    hub.messages.subscribe(observe)


def test_a_write_while_the_members_are_disposed_is_accepted() -> None:
    """R13.3 step 3 (D2): the owner did not publish Disposed yet."""
    vm = Host()
    found: list[object] = []

    def write() -> None:
        vm.set(n=5)
        found.extend([vm.state, vm.n])

    vm._member(Host, name="m").on["dispose"] = write
    vm.construct()
    vm.dispose()
    assert found == ["CONSTRUCTED", 5]


def test_a_computed_over_a_disposed_member_keeps_its_last_values() -> None:
    """R5.6 (D4)."""
    hub = MessageHub()
    owner = Host(hub, "owner")
    child = owner._member(Host, name="child")
    owner.construct()
    label = probe(
        hub, lambda: f"{'' if child.is_constructed else 'gone:'}{child.mode}{owner.n}", "label"
    )
    seen: list[str] = []
    on_name(hub, label, "value", lambda: seen.append(label.value))
    child.set(mode="b")
    child.dispose()
    child.set(mode="c")
    owner.set(n=1)
    assert seen == ["b0", "gone:b0", "gone:b1"]


def test_a_source_disposed_in_the_middle_of_a_drain_leaves_its_readers_consistent() -> None:
    """R5.6, R9.5 (D5)."""
    hub = MessageHub()
    settings = Source(hub, "settings", n=1)
    a, b = (probe(hub, lambda: settings.n * 10, name) for name in "ab")
    seen: list[str] = []
    on_name(hub, a, "value", settings.dispose)
    for reader in (a, b):
        on_name(hub, reader, "value", lambda: seen.append(f"{a.value}/{b.value}"))
    settings.set(n=2)
    settings.set(n=3)
    assert seen == ["20/20", "20/20"]


def test_an_owner_disposed_by_its_members_on_construct_ends_disposed() -> None:
    """R13.1, R13.3 (D6): no reaction starts."""
    vm = Host()
    first = vm._member(Host, name="first", log=vm.log)
    first.on["construct"] = vm.dispose
    second = vm._member(Host, name="second", log=vm.log)
    vm.track("e", lambda: vm.n)
    vm.construct()
    assert [each.status for each in (vm, first, second)] == [DISPOSED] * 3
    assert vm.log == [
        *("host.construct", "first.construct"),
        *("first.dispose", "second.dispose", "host.dispose"),
    ]


def test_a_memo_or_a_computed_that_was_never_read_still_calls_its_function() -> None:
    """R5.6 (DD3, DD4)."""

    class Box(Host):
        def __init__(self) -> None:
            super().__init__()
            self.memo = self._memo(lambda _previous: 42)
            self._computed("doubled")

        @property
        def doubled(self) -> int:
            return 42

    box = Box()
    box.dispose()
    assert (box.memo.value, box.doubled) == (42, 42)


def test_a_view_model_disposed_during_a_producer_flush_announces_its_accepted_writes(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R9.5, R9.8 (DD5): the direct send that begins after the disposal is dropped."""
    hub = MessageHub()
    vm = Host(hub)

    def run() -> None:
        if vm.n:
            vm.set(other=1, mode="b")
            vm._notify_property_changed("legacy")

    vm._effect(run)
    vm.construct()
    on_name(hub, vm, "other", vm.dispose)
    names = hub_names(hub)
    vm.set(n=1)
    assert vm.status is DISPOSED
    assert names == ["host.n", "host.other", "host.mode"]
    assert stream_fed(caplog) == []


def test_a_write_accepted_before_a_disposal_in_a_drain_is_announced() -> None:
    """R9.5 (DD7): as the hand-written equivalent is."""
    hub = MessageHub()
    dialog = Host(hub, "dialog")
    hand = Legacy(hub, "hand")
    trigger = Trigger(hub)

    def close() -> None:
        dialog.set(mode="ok")
        dialog.dispose()
        hand.bump()
        hand.dispose()

    on_trigger(hub, trigger, close)
    names = hub_names(hub)
    trigger.set(go=True)
    assert names == ["trigger.go", "dialog.mode", "hand.count"]


def test_a_cleanup_that_disposes_its_own_view_model_during_a_destruct_ends_disposed(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R13.2 step 3, R13.3 (DD6): the later stops still run, and no hook does."""
    vm = Host()
    vm.set_up("first")

    def run() -> Any:
        vm.log.append(f"run:{vm.n}")
        return vm.dispose

    vm._effect(run)
    vm.set_up("last")
    vm.construct()
    take(vm.log)
    vm.destruct()
    vm.set(n=1)
    assert vm.status is DISPOSED
    assert vm.log == ["last-", "first-", "host.dispose"]
    assert stream_fed(caplog) == []


def test_a_reaction_that_disposes_another_view_models_reaction_target() -> None:
    """R9.2: a queued run of a view-model that was disposed meanwhile is dropped."""
    source = Host(name="source")
    first = Host(name="first")
    second = Host(name="second", **services())
    first._effect(lambda: second.dispose() if source.n else None)
    second.track("s", lambda: source.n)
    first.construct()
    second.construct()
    source.set(n=1)
    assert second.log == ["second.construct", "s+0", "s-0", "second.dispose"]
