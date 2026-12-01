"""Executable form of the custom view-model recipe (#1577).

The class between the docs-snippet markers is shown verbatim, dedented, in
docs/content/getting-started/python.md; `make docs-check` keeps them equal.
No conformance ID: this is a recipe over ComponentVM, not a primitive.
"""

from __future__ import annotations

from vmx import (
    NULL_DISPATCHER,
    ComponentVM,
    Dispatcher,
    Message,
    MessageHub,
    MessageHubProto,
    PropertyChangedMessage,
    RelayCommand,
)


# docs-snippet:start counter-view-model
class CounterVM(ComponentVM):
    def __init__(self, *, hub: MessageHubProto[Message], dispatcher: Dispatcher) -> None:
        super().__init__(name="counter", hub=hub, dispatcher=dispatcher)
        self._count = 0
        self.increment_command: RelayCommand = self._own(
            RelayCommand.builder().task(self._increment).build()
        )

    @property
    def count(self) -> int:
        return self._count

    @count.setter
    def count(self, value: int) -> None:
        if value == self._count:
            return  # the setter, not the helper, owns the equality check
        self._count = value
        self._notify_property_changed("count")

    def _increment(self) -> None:
        self.count += 1

    # docs-snippet:end counter-view-model


def _counter(hub: MessageHub[Message]) -> CounterVM:
    vm = CounterVM(hub=hub, dispatcher=NULL_DISPATCHER)
    vm.construct()
    return vm


def _count_changes(
    hub: MessageHub[Message], vm: CounterVM
) -> tuple[list[PropertyChangedMessage], list[str]]:
    hub_changes: list[PropertyChangedMessage] = []
    local_changes: list[str] = []

    def record_hub(message: Message) -> None:
        if (
            isinstance(message, PropertyChangedMessage)
            and message.sender is vm
            and message.property_name == "count"
        ):
            hub_changes.append(message)

    def record_local(name: str) -> None:
        if name == "count":
            local_changes.append(name)

    hub.messages.subscribe(record_hub)
    vm.property_changed.subscribe(record_local)
    return hub_changes, local_changes


def test_an_accepted_change_notifies_the_hub_and_the_view_model_once() -> None:
    hub: MessageHub[Message] = MessageHub()
    vm = _counter(hub)
    hub_changes, local_changes = _count_changes(hub, vm)

    vm.increment_command.execute()

    assert vm.count == 1
    assert len(hub_changes) == 1
    assert len(local_changes) == 1


def test_setting_the_same_value_publishes_nothing() -> None:
    hub: MessageHub[Message] = MessageHub()
    vm = _counter(hub)
    hub_changes, local_changes = _count_changes(hub, vm)

    vm.count = 0

    assert hub_changes == []
    assert local_changes == []


def test_a_disposed_view_model_publishes_no_count_change() -> None:
    hub: MessageHub[Message] = MessageHub()
    vm = _counter(hub)
    hub_changes, local_changes = _count_changes(hub, vm)
    vm.dispose()
    # dispose() itself emits status and is_constructed; only "count" is asserted.

    vm.count = 5

    assert hub_changes == []
    assert local_changes == []


def test_the_command_refuses_to_run_after_dispose() -> None:
    hub: MessageHub[Message] = MessageHub()
    vm = _counter(hub)
    assert vm.increment_command.can_execute()

    vm.dispose()

    assert not vm.increment_command.can_execute()
