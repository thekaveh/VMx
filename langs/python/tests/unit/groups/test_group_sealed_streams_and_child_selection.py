"""GroupVM seals its collection-changed stream, disables child select and reuses one adaptor."""

from __future__ import annotations

from typing import Any

from reactivex.subject import Subject

from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.groups.builders import GroupVMBuilder
from vmx.groups.group_vm import GroupVM
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub


def _hub() -> MessageHub[Any]:
    return MessageHub()


def _dispatcher() -> RxDispatcher:
    return RxDispatcher.immediate()


def _assert_sealed(observable: object) -> None:
    """A sealed observable exposes neither ``on_next`` nor ``dispose``."""
    assert not isinstance(observable, Subject)
    assert not hasattr(observable, "on_next")
    assert not hasattr(observable, "on_completed")
    assert not hasattr(observable, "dispose")


def test_vmx_013_group_on_collection_changed_is_sealed() -> None:
    grp: GroupVM[ComponentVM] = (
        GroupVMBuilder[ComponentVM]()
        .name("g")
        .services(_hub(), _dispatcher())
        .children(lambda: ())
        .build()
    )
    # Was typed (and returned) as a raw Subject — now a sealed Observable.
    _assert_sealed(grp.on_collection_changed)
    assert grp.on_collection_changed is not grp._collection_changed_subject


def test_vmx_077_group_child_select_command_is_disabled() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    child = ComponentVMBuilder().name("child").services(hub, dispatcher).build()
    grp: GroupVM[ComponentVM] = (
        GroupVMBuilder[ComponentVM]()
        .name("g")
        .services(hub, dispatcher)
        .children(lambda: [child])
        .build()
    )
    grp.construct()  # constructs the child too

    selected = grp[0]
    assert selected.can_select() is False
    assert selected.select_command.can_execute() is False


def test_vmx_077_group_reuses_single_parent_adaptor() -> None:
    grp: GroupVM[ComponentVM] = (
        GroupVMBuilder[ComponentVM]()
        .name("g")
        .services(_hub(), _dispatcher())
        .children(lambda: ())
        .build()
    )
    assert grp._as_parent() is grp._as_parent()
