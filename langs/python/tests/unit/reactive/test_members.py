"""Members registered with an owner (phase 5, R11; ADR-0236).

``_member`` and its class form, the refusals and the containers that refuse an
owned view-model (R11.1 to R11.3), the member walks of construct and destruct
(R13.1 step 4, R13.2 step 4), the dispose order (R13.3 step 3), late
registration (R11.4), removal at disposal (R11.5) and the member part of the
activation (R4.1 step 2, R4.2 c, d). Ports ``members.test.ts``, the "(c, d)" case
of ``activation.test.ts`` and the R11.5 case of ``fix-r2.test.ts``. The walks of
``vmx.tree`` are in ``test_member_walks.py``.
"""

from __future__ import annotations

import logging
from collections.abc import Callable, Iterator
from typing import Any

import pytest

from tests.unit.reactive.library_support import Tree
from tests.unit.reactive.member_support import HookError, Leaf, Shelf, names, pump, statuses, take
from tests.unit.reactive.native_support import Probe
from tests.unit.reactive.support import thrown_by
from tests.unit.reactive.vm_support import Reader, Source, hub_names, services
from vmx._reactive.activation import activate
from vmx._reactive.errors import ReactiveWriteError
from vmx.aggregates.aggregate_vm import AggregateVM1
from vmx.components._ownership import _exclusive_ownership_reservation_batch
from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.forwarding.component import ForwardingComponentVM
from vmx.groups.group_vm import GroupVM
from vmx.hierarchical.hierarchical_vm import BatchAttachRejectionReason
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.message_hub import MessageHub
from vmx.testing import ManualDispatcher

CONSTRUCTED = ConstructionStatus.CONSTRUCTED
CONSTRUCTING = ConstructionStatus.CONSTRUCTING
DESTRUCTED = ConstructionStatus.DESTRUCTED
DESTRUCTING = ConstructionStatus.DESTRUCTING
DISPOSED = ConstructionStatus.DISPOSED


class Family:
    """One hub and one log for the view-models of a test."""

    def __init__(self) -> None:
        self.hub = MessageHub()
        self.log: list[str] = []
        self.services = services(self.hub)

    def leaf(self, name: str, **options: Any) -> Leaf:
        return Leaf(name=name, log=self.log, **{**self.services, **options})

    def take(self) -> list[str]:
        return take(self.log)


@pytest.fixture
def family() -> Family:
    return Family()


@pytest.fixture(params=[True, False], ids=["native_on", "native_off"])
def either_switch(request: pytest.FixtureRequest) -> None:
    request.getfixturevalue("native_tracking" if request.param else "native_tracking_off")


# ── Injection (R11.1, R11.2) ─────────────────────────────────────────────────


def test_the_class_form_passes_the_owners_services_and_registers_the_result() -> None:
    """R11.1, R11.2."""
    dispatcher = ManualDispatcher()
    owner = Leaf(name="O", log=[], hub=MessageHub(), dispatcher=dispatcher)
    member = owner._member(Leaf, name="M", log=[])
    assert member.hub is owner.hub
    assert member._dispatcher is dispatcher
    assert owner._registered_members() == [member]
    assert owner._member(member) is member, "a repeat returns the member"
    assert owner._registered_members() == [member]


@pytest.mark.parametrize("service", ["hub", "dispatcher"])
def test_the_class_form_refuses_a_service_before_it_constructs(service: str) -> None:
    """R11.2."""
    built: list[str] = []

    class Built(Leaf):
        def __init__(self, **options: Any) -> None:
            built.append("built")
            super().__init__(**options)

    owner = ComponentVM(name="O", **services())
    with pytest.raises(TypeError, match=service):
        owner._member(Built, name="M", log=[], **{service: object()})
    with pytest.raises(TypeError, match="options"):
        owner._member(ComponentVM(name="M", **services()), name="N")  # type: ignore[call-overload]
    assert (built, owner._registered_members()) == ([], [])


def test_a_decorator_registers_on_its_identity_and_a_decorated_member_follows_its_own(
    family: Family,
) -> None:
    """R3.8, R11.1, R11.3, R11.5."""
    inner = ComponentVMOf(name="I", model=0, **family.services)
    member = ForwardingComponentVM(inner)._member(Leaf, name="M", log=family.log)
    assert member._member_owner is inner
    assert ForwardingComponentVM(inner)._registered_members() == [member]
    with pytest.raises(RuntimeError, match="its own member"):
        inner._member(ForwardingComponentVM(inner))

    owner = family.leaf("O")
    wrapped = ComponentVMOf(name="W", model=0, **family.services)
    face = owner._member(ForwardingComponentVM(wrapped))
    assert wrapped._member_owner is owner
    assert owner._member(wrapped) is wrapped
    assert owner._registered_members() == [face]
    owner.construct()
    assert wrapped.status is CONSTRUCTED
    wrapped.dispose()
    assert owner._registered_members() == []
    assert wrapped._member_owner is None


# ── Refusals (R11.3, R5.7) ───────────────────────────────────────────────────


def test_each_refusal_raises_and_registers_nothing(family: Family) -> None:
    """R11.3."""
    top = family.leaf("T")
    owner = top._member(family.leaf("O"))
    first = owner._member(family.leaf("M1"))
    other = family.leaf("other")
    held = other._own_member(family.leaf("held"))
    composite: CompositeVM[ComponentVMBase] = CompositeVM(name="C", **family.services)
    child = family.leaf("child")
    composite.add(child)
    root, node, deep = (Tree(family.hub, name) for name in ("root", "node", "deep"))
    root.add_child(node)
    node.add_child(deep)
    outer: CompositeVM[ComponentVMBase] = CompositeVM(name="outer", **family.services)
    inner: CompositeVM[ComponentVMBase] = CompositeVM(name="inner", **family.services)
    contained = family.leaf("contained")
    inner.add(contained)
    outer.add(inner)

    refused: list[tuple[ComponentVMBase, ComponentVMBase, str]] = [
        (owner, owner, "its own member"),
        (other, first, "already has an owner"),
        (owner, held, "already has an owner"),
        (owner, child, "container parent"),
        (owner, node, "container parent"),
        (owner, top, "owner cycle"),
        (first, top, "owner cycle"),
        (contained, outer, "owner cycle"),
        (deep, root, "owner cycle"),
    ]
    for registering, member, reason in refused:
        members = registering._registered_members()
        link = member._ownership_identity._member_owner
        with pytest.raises(RuntimeError, match=reason):
            registering._member(member)
        assert registering._registered_members() == members
        assert member._ownership_identity._member_owner is link


def test_own_member_refuses_a_hierarchy_node_that_contains_its_owner() -> None:
    """R11.3, spec/02 §7.1: one owner-cycle walk for both helpers."""
    hub = MessageHub()
    root, node = Tree(hub, "root"), Tree(hub, "node")
    root.add_child(node)
    with pytest.raises(RuntimeError, match="ownership cycle"):
        node._own_member(root)
    assert node._owned_members == []


def test_a_view_model_in_an_ownership_transaction_is_refused(family: Family) -> None:
    """R11.3: an add or a transfer on this thread holds the ownership identity."""
    owner = family.leaf("O")
    member = family.leaf("M")
    with _exclusive_ownership_reservation_batch((member,)):
        with pytest.raises(RuntimeError, match="in progress"):
            owner._member(member)
    assert (owner._registered_members(), member._member_owner) == ([], None)


@pytest.mark.parametrize("form", ["instance", "class"])
def test_member_inside_a_computed_raises_and_registers_nothing(form: str) -> None:
    """R5.7, R11.1, R16.7: also with native tracking off."""
    built: list[Leaf] = []

    class Built(Leaf):
        def __init__(self, **options: Any) -> None:
            super().__init__(**options)
            built.append(self)

    owner = ComponentVM(name="O", **services())
    candidate = ComponentVM(name="M", **services())
    register: Callable[[], object] = (
        (lambda: owner._member(candidate))
        if form == "instance"
        else (lambda: owner._member(Built, name="M", log=[]))
    )
    reader = Probe(MessageHub(), register)
    activate(reader)
    assert isinstance(thrown_by(lambda: reader.value), ReactiveWriteError)
    assert (owner._registered_members(), candidate._member_owner, built) == ([], None, [])


# ── Sequences (R13.1 step 4, R13.2 step 4, R13.3 step 3) ─────────────────────


@pytest.mark.usefixtures("either_switch")
def test_the_members_construct_after_the_hook_and_destruct_before_it(family: Family) -> None:
    """R11.1, R13.1 step 4, R13.2 step 4, R13.3 step 3."""
    owner = family.leaf("O")
    for name in ("M1", "M2"):
        owner._member(family.leaf(name))
    seen = statuses(family.hub)
    owner.construct()
    assert family.take() == ["O.construct", "M1.construct", "M2.construct"]
    assert [entry for entry in seen if entry.endswith(":CONSTRUCTED")] == [
        "M1:CONSTRUCTED",
        "M2:CONSTRUCTED",
        "O:CONSTRUCTED",
    ]
    owner.destruct()
    assert family.take() == ["M2.destruct", "M1.destruct", "O.destruct"]
    owner.construct()
    family.take()
    owner.reconstruct()
    assert family.take() == [
        *("M2.destruct", "M1.destruct", "O.destruct"),
        *("O.construct", "M1.construct", "M2.construct"),
    ]
    seen.clear()
    owner.dispose()
    assert family.take() == ["M1.dispose", "M2.dispose", "O.dispose"]
    assert seen == ["M1:DISPOSED", "M2:DISPOSED", "O:DISPOSED"]


@pytest.mark.parametrize("auto_construct", [False, True], ids=["plain", "commit_step"])
def test_a_containers_children_come_first_at_construct_and_dispose_and_last_at_destruct(
    family: Family, auto_construct: bool
) -> None:
    """R13.1 step 4, R13.2 step 4, R13.3 step 3; spec/06 §5.1 for the commit step."""
    owner = Shelf(name="O", log=family.log, auto_construct_on_add=auto_construct, **family.services)
    for name in ("C1", "C2"):
        owner.add(family.leaf(name))
    reads: list[ConstructionStatus] = []
    for name in ("M1", "M2"):
        member = owner._member(family.leaf(name))
        member.on["construct"] = lambda: reads.append(owner.status)
    seen = statuses(family.hub)
    owner.construct()
    assert family.take() == [f"{name}.construct" for name in ("O", "C1", "C2", "M1", "M2")]
    assert reads == [CONSTRUCTING] * 2
    assert seen[-1] == "O:CONSTRUCTED"
    owner.destruct()
    assert family.take() == [f"{name}.destruct" for name in ("M2", "M1", "O", "C1", "C2")]
    owner.dispose()
    assert family.take() == [f"{name}.dispose" for name in ("C1", "C2", "M1", "M2")]


def test_a_groups_members_construct_before_its_commit_step(family: Family) -> None:
    """R13.1 step 4, spec/07."""
    group: GroupVM[ComponentVMBase] = GroupVM(
        name="G", auto_construct_on_add=True, **family.services
    )
    group.add(family.leaf("C"))
    group._member(family.leaf("M")).on["construct"] = lambda: family.log.append(group.status.name)
    group.construct()
    assert family.take() == ["C.construct", "M.construct", "CONSTRUCTING"]
    assert group.status is CONSTRUCTED


@pytest.mark.parametrize("auto_construct", [False, True], ids=["plain", "commit_step"])
def test_the_initial_current_is_applied_before_the_members_construct(
    family: Family, auto_construct: bool
) -> None:
    """R13.1 step 4: the members follow the whole child walk (spec/06 §3.2)."""
    shelf: CompositeVM[ComponentVMBase] = CompositeVM(
        name="S",
        auto_construct_on_add=auto_construct,
        current=lambda rows: next(iter(rows)),
        **family.services,
    )
    row = family.leaf("row")
    shelf.add(row)
    found: list[object] = []
    shelf._member(family.leaf("M")).on["construct"] = lambda: found.append(shelf.current)
    shelf.construct()
    assert found == [row]


def test_an_aggregates_component_comes_before_its_member(family: Family) -> None:
    """R13.1 step 4, spec/08."""
    slot = family.leaf("S")
    aggregate = AggregateVM1(name="A", component_1=lambda: slot, **family.services)
    aggregate._member(family.leaf("M"))
    aggregate.construct()
    aggregate.destruct()
    assert family.take() == ["S.construct", "M.construct", "M.destruct", "S.destruct"]


def test_a_failing_member_fails_the_construct_and_the_first_stays_constructed(
    family: Family,
) -> None:
    """R13.1 step 4, spec/02 §2.5, §6.1."""
    owner = family.leaf("O")
    first, second = (owner._member(family.leaf(name)) for name in ("M1", "M2"))
    second.fails.add("construct")
    with pytest.raises(HookError, match="M2"):
        owner.construct()
    assert [vm.status for vm in (owner, first, second)] == [DESTRUCTED, CONSTRUCTED, DESTRUCTED]
    second.fails.clear()
    owner.construct()
    assert [vm.status for vm in (owner, first, second)] == [CONSTRUCTED] * 3


def test_a_failing_member_in_destruct_leaves_the_owner_constructed(family: Family) -> None:
    """R13.2 step 4, LIFE-014."""
    owner = family.leaf("O")
    first, second = (owner._member(family.leaf(name)) for name in ("M1", "M2"))
    owner.construct()
    family.take()
    first.fails.add("destruct")
    for transition in (owner.destruct, owner.reconstruct):
        with pytest.raises(HookError, match="M1"):
            transition()
        assert owner.status is CONSTRUCTED
        assert "O.destruct" not in family.take()
    assert (first.status, second.status) == (CONSTRUCTED, DESTRUCTED)


def test_a_member_walk_that_a_disposal_stopped_runs_no_on_destruct(family: Family) -> None:
    """R13.2 step 4, LIFE-015."""
    owner = family.leaf("O")
    member = owner._member(family.leaf("M"))
    owner.construct()
    family.take()
    member.on["destruct"] = owner.dispose
    owner.destruct()
    assert family.take() == ["M.destruct", "M.dispose", "O.dispose"]
    assert owner.status is DISPOSED


# ── Background members and owners ────────────────────────────────────────────


@pytest.fixture
def manual(family: Family) -> ManualDispatcher:
    dispatcher = ManualDispatcher()
    family.services["dispatcher"] = dispatcher
    return dispatcher


def test_a_background_member_keeps_the_owner_constructing(
    family: Family, manual: ManualDispatcher
) -> None:
    """R13.1 step 4, spec/02 §6.1."""
    owner = family.leaf("O")
    first = owner._member(family.leaf("M1", background=True))
    second = owner._member(family.leaf("M2"))
    owner.construct()
    assert [vm.status for vm in (owner, first, second)] == [CONSTRUCTING, CONSTRUCTING, DESTRUCTED]
    pump(manual)
    assert [vm.status for vm in (owner, first, second)] == [CONSTRUCTED] * 3
    assert family.take() == ["O.construct", "M1.construct", "M2.construct"]


def test_the_members_wait_for_a_deferral_of_on_construct(
    family: Family, manual: ManualDispatcher
) -> None:
    """R13.1 steps 3 and 4."""
    owner = family.leaf("O")
    helper = family.leaf("H", background=True)
    owner.on["construct"] = lambda: owner._complete_lifecycle_hook_after(
        owner._transition_children([helper], construct=True)
    )
    member = owner._member(family.leaf("M", background=True))
    owner.construct()
    manual.flush_background()
    assert (helper.status, member.status) == (CONSTRUCTING, DESTRUCTED)
    pump(manual)
    assert (owner.status, member.status) == (CONSTRUCTED, CONSTRUCTED)
    assert family.take() == ["O.construct", "H.construct", "M.construct"]


@pytest.mark.parametrize("auto_construct", [False, True], ids=["plain", "commit_step"])
def test_a_containers_members_wait_for_a_background_child(
    family: Family, manual: ManualDispatcher, auto_construct: bool
) -> None:
    """R13.1 step 4, spec/06 §5.1."""
    shelf = Shelf(name="O", log=family.log, auto_construct_on_add=auto_construct, **family.services)
    shelf.add(family.leaf("C", background=True))
    member = shelf._member(family.leaf("M", background=True))
    shelf.construct()
    assert (shelf.status, member.status) == (CONSTRUCTING, DESTRUCTED)
    pump(manual)
    assert (shelf.status, member.status) == (CONSTRUCTED, CONSTRUCTED)
    assert family.take() == ["O.construct", "C.construct", "M.construct"]


def test_on_destruct_waits_for_a_background_member_and_can_defer_again(
    family: Family, manual: ManualDispatcher
) -> None:
    """R13.2 steps 4 and 5: ``_on_destruct`` then runs in a hook of its own."""
    owner = family.leaf("O")
    helper = family.leaf("H", background=True)
    owner._member(family.leaf("M", background=True))
    for step, construct in (("construct", True), ("destruct", False)):

        def transition(construct: bool = construct) -> None:
            owner._complete_lifecycle_hook_after(
                owner._transition_children([helper], construct=construct)
            )

        owner.on[step] = transition
    owner.construct()
    pump(manual)
    family.take()

    owner.destruct()
    assert (owner.status, family.take()) == (DESTRUCTING, [])
    pump(manual)
    assert (owner.status, helper.status) == (DESTRUCTED, DESTRUCTED)
    assert family.take() == ["M.destruct", "O.destruct", "H.destruct"]

    owner.construct()
    pump(manual)
    family.take()
    owner.reconstruct()
    assert owner.status is DESTRUCTING
    pump(manual)
    assert owner.status is CONSTRUCTED
    assert family.take() == [
        *("M.destruct", "O.destruct", "H.destruct"),
        *("O.construct", "H.construct", "M.construct"),
    ]


def test_a_background_owner_walks_its_members_in_its_background_hook(
    family: Family, manual: ManualDispatcher
) -> None:
    """R13.1 step 4, R13.2 step 4, spec/11 §4."""
    owner = family.leaf("O", background=True)
    for name in ("M1", "M2"):
        owner._member(family.leaf(name))
    owner.construct()
    manual.flush_background()
    assert family.take() == ["O.construct", "M1.construct", "M2.construct"]
    assert owner.status is CONSTRUCTING, "the commit waits for the foreground"
    pump(manual)
    owner.destruct()
    manual.flush_background()
    assert family.take() == ["M2.destruct", "M1.destruct", "O.destruct"]
    pump(manual)
    assert owner.status is DESTRUCTED


def test_a_background_owner_runs_a_late_on_destruct_on_the_background(
    family: Family, manual: ManualDispatcher
) -> None:
    """R13.2 steps 4 and 5, spec/11 §4."""
    owner = family.leaf("O", background=True)
    owner._member(family.leaf("M", background=True))
    owner.construct()
    pump(manual)
    family.take()
    owner.destruct()
    manual.flush_background()
    manual.flush_foreground()
    assert family.take() == ["M.destruct"]
    assert (manual.background_queued_count, owner.status) == (1, DESTRUCTING)
    pump(manual)
    assert (family.take(), owner.status) == (["O.destruct"], DESTRUCTED)


@pytest.mark.parametrize("operation", ["destruct", "reconstruct"])
def test_a_late_on_destruct_that_fails_rolls_back_and_is_logged(
    family: Family,
    manual: ManualDispatcher,
    caplog: pytest.LogCaptureFixture,
    operation: str,
) -> None:
    """R13.2 step 5, LIFE-014: the call returned before, so the failure has no caller."""
    owner = family.leaf("O")
    member = owner._member(family.leaf("M", background=True))
    owner.construct()
    pump(manual)
    owner.fails.add("destruct")
    with caplog.at_level(logging.ERROR, logger="vmx.components.base"):
        getattr(owner, operation)()
        assert pump(manual) == []
    assert (owner.status, member.status) == (CONSTRUCTED, DESTRUCTED)
    records = [record for record in caplog.records if record.name == "vmx.components.base"]
    assert [getattr(record, "vmx_channel", None) for record in records] == [
        "ComponentVMBase.destruct"
    ]
    owner.fails.clear()
    owner.destruct()
    pump(manual)
    assert owner.status is DESTRUCTED, "the guard is clear"


def test_a_background_member_that_fails_rolls_the_owner_back(
    family: Family, manual: ManualDispatcher
) -> None:
    """R13.1 step 4, LIFE-017."""
    owner = family.leaf("O")
    member = owner._member(family.leaf("M", background=True))
    member.fails.add("construct")
    owner.construct()
    assert [str(error) for error in pump(manual)] == ["M"], "the member reports its own hook"
    assert (owner.status, member.status) == (DESTRUCTED, DESTRUCTED)
    member.fails.clear()
    owner.construct()
    pump(manual)
    assert owner.status is CONSTRUCTED


def test_a_destruct_whose_member_failed_leaves_no_stage_behind(
    family: Family, manual: ManualDispatcher
) -> None:
    """R13.2 steps 4 and 5: the next destruct runs ``_on_destruct`` once."""
    owner = family.leaf("O")
    helper = family.leaf("H", background=True)
    member = owner._member(family.leaf("M", background=True))
    owner.construct()
    pump(manual)
    helper.construct()
    pump(manual)
    member.fails.add("destruct")
    owner.destruct()
    pump(manual)
    assert owner.status is CONSTRUCTED
    member.dispose()
    owner.on["destruct"] = lambda: owner._complete_lifecycle_hook_after(
        owner._transition_children([helper], construct=False)
    )
    family.take()
    owner.destruct()
    pump(manual)
    assert (owner.status, family.take()) == (DESTRUCTED, ["O.destruct", "H.destruct"])


def test_a_disposal_while_the_owner_waits_for_a_member_publishes_nothing_more(
    family: Family, manual: ManualDispatcher
) -> None:
    """R13.3, spec/02 §2.4."""
    owner = family.leaf("O")
    owner._member(family.leaf("M", background=True))
    owner.construct()
    pump(manual)
    family.take()
    seen = statuses(family.hub)
    owner.destruct()
    owner.dispose()
    pump(manual)
    assert "O.destruct" not in family.take()
    assert [entry for entry in seen if entry.startswith("O:")] == ["O:DESTRUCTING", "O:DISPOSED"]


# ── Late registration (R11.4) and removal (R11.5) ────────────────────────────


def test_late_registration_follows_the_owners_status(family: Family) -> None:
    """R11.4."""
    owner = family.leaf("O")
    early = owner._member(family.leaf("early"))
    assert early.status is DESTRUCTED, "a Destructed owner constructs it later"
    found: list[ConstructionStatus] = []

    def register_in_hook() -> None:
        found.append(owner._member(family.leaf("in_hook")).status)

    owner.on["construct"] = register_in_hook
    owner.construct()
    owner.on.clear()
    assert found == [DESTRUCTED], "it joins the walk"
    assert family.take() == ["O.construct", "early.construct", "in_hook.construct"]

    assert owner._member(family.leaf("immediate")).status is CONSTRUCTED
    failing = family.leaf("failing")
    failing.fails.add("construct")
    with pytest.raises(HookError, match="failing"):
        owner._member(failing)
    assert failing in owner._registered_members(), "it stays registered"
    owner.destruct()
    assert owner._member(family.leaf("waiting")).status is DESTRUCTED
    family.take()
    failing.fails.clear()
    owner.construct()
    assert family.take() == [
        f"{name}.construct" for name in ("O", "early", "in_hook", "immediate", "failing", "waiting")
    ]
    owner.dispose()
    after = family.leaf("after")
    assert owner._member(after) is after
    assert after.status is DISPOSED, "a Disposed owner disposes it at once"


def test_a_member_registered_during_the_walk_is_visited(family: Family) -> None:
    """R11.4: the walk repeats until no unvisited member remains."""
    owner = family.leaf("O")
    first = owner._member(family.leaf("M1"))
    owner._member(family.leaf("M2"))
    first.on["construct"] = lambda: owner._member(family.leaf("N"))
    owner.construct()
    assert family.take() == [f"{name}.construct" for name in ("O", "M1", "M2", "N")]


def test_a_registration_after_the_walk_constructs_at_once(
    family: Family, manual: ManualDispatcher
) -> None:
    """R11.4: Constructing, after the walk; and again in the next construct."""
    owner = family.leaf("O", background=True)
    for late in ("late1", "late2"):
        owner.construct()
        manual.flush_background()
        assert owner.status is CONSTRUCTING
        assert owner._member(family.leaf(late)).status is CONSTRUCTED
        pump(manual)
        owner.destruct()
        pump(manual)
        assert owner._registered_members()[-1].status is DESTRUCTED
    found: list[ConstructionStatus] = []
    owner.on["construct"] = lambda: found.append(owner._member(family.leaf("late3")).status)
    owner.construct()
    pump(manual)
    assert found == [DESTRUCTED], "a new construct has a new walk"
    assert owner._registered_members()[-1].status is CONSTRUCTED


def test_a_member_already_constructing_is_joined(family: Family, manual: ManualDispatcher) -> None:
    """R11.4, spec/02 §6.1."""
    owner = family.leaf("O")
    owner.construct()
    member = family.leaf("M", background=True)
    member.construct()
    assert owner._member(member).status is CONSTRUCTING
    pump(manual)
    assert member.status is CONSTRUCTED
    assert family.take() == ["O.construct", "M.construct"]


def test_an_owner_whose_disposal_started_disposes_a_new_member(family: Family) -> None:
    """R11.4: before the refusals run, so also a view-model with a container parent."""
    owner = family.leaf("O")
    composite: CompositeVM[ComponentVMBase] = CompositeVM(name="C", **family.services)
    contained = family.leaf("contained")
    composite.add(contained)
    late: list[ComponentVMBase] = []

    def register_late() -> None:
        late.append(owner._member(family.leaf("late")))
        late.append(owner._member(contained))

    owner._member(family.leaf("M")).on["dispose"] = register_late
    owner.dispose()
    assert [vm.status for vm in late] == [DISPOSED, DISPOSED]
    assert family.take() == [f"{n}.dispose" for n in ("M", "late", "contained", "O")]


def test_a_container_whose_disposal_is_deferred_disposes_a_new_member(family: Family) -> None:
    """R11.4, R13.3 step 1: the disposal starts at the ``dispose()`` call."""
    owner: CompositeVM[ComponentVMBase] = CompositeVM(name="C", **family.services)
    found: list[ConstructionStatus] = []

    def dispose_and_register(_event: object) -> None:
        owner.dispose()
        found.append(owner._member(family.leaf("late")).status)

    owner.on_collection_changed.subscribe(dispose_and_register)
    owner.add(family.leaf("child"))
    assert (found, owner.status) == ([DISPOSED], DISPOSED)


def test_a_view_model_whose_disposal_started_registers_nothing(family: Family) -> None:
    """R11.4, R11.5."""
    owner = family.leaf("O")
    done = family.leaf("done")
    done.on["dispose"] = lambda: owner._member(done)
    done.dispose()
    assert owner._member(done) is done
    assert (owner._registered_members(), done._member_owner) == ([], None)


def test_a_member_disposed_elsewhere_leaves_its_owner(family: Family) -> None:
    """R11.5; a view-model of ``_own_member`` keeps its registration (ADR-0236 §2.1 rule 5)."""
    owner = family.leaf("O")
    first, second = (owner._member(family.leaf(name)) for name in ("M1", "M2"))
    held = owner._own_member(family.leaf("held"))
    first.dispose()
    held.dispose()
    assert owner._owned_members == [second, held]
    assert (first._member_owner, held._member_owner) == (None, owner)
    family.take()
    owner.construct()
    assert family.take() == ["O.construct", "M2.construct"]


def test_a_view_model_registered_with_both_helpers_keeps_its_place(family: Family) -> None:
    """R11.1: it is a member; ``_own_member`` alone is disposal only."""
    owner = family.leaf("O")
    a, b, c = (owner._own_member(family.leaf(name)) for name in "abc")
    owner._member(c)
    owner._member(a)
    d = owner._member(family.leaf("d"))
    assert owner._own_member(d) is d
    assert names(owner._registered_members()) == ["a", "c", "d"]
    owner.construct()
    assert family.take() == [f"{name}.construct" for name in ("O", "a", "c", "d")]
    assert b.status is DESTRUCTED
    owner.dispose()
    assert family.take() == [f"{name}.dispose" for name in ("a", "b", "c", "d", "O")]
    assert (a._member_owner, a._lifecycle_member) == (None, False)


# ── Activation (R4.1 step 2, R4.2 c, d) ──────────────────────────────────────


def test_an_activation_reaches_the_members_before_the_children() -> None:
    """R4.1 step 2, R4.2 (c), (d)."""
    hub = MessageHub()
    source = Source(hub)
    log: list[str] = []

    class Owner(CompositeVM[Reader]):
        def __init__(self) -> None:
            super().__init__(name="O", **services(hub))
            self._computed("total")

        @property
        def total(self) -> int:
            log.append("eval:O:1")
            return source.n

    owner = Owner()
    owner.add(Reader(hub, source, "C", log))
    member = owner._member(Reader(hub, source, "M", log))
    member._member(Reader(hub, source, "MM", log))
    assert log == []
    activate(owner)
    assert log == [f"eval:{name}:1" for name in ("MM", "M", "C", "O")]
    log.clear()
    late = owner._member(Reader(hub, source, "late", log))
    assert log == ["eval:late:1"], "a member of an activated owner is activated"
    announced = hub_names(hub)
    source.set(n=10)
    assert set(announced) == {
        "source.n",
        "O.total",
        *(f"{name}.twice" for name in ("C", "M", "MM", "late")),
    }
    assert late.twice == 20
    log.clear()
    idle = ComponentVM(name="idle", **services(hub))
    idle._member(Reader(hub, source, "quiet", log))
    assert log == [], "an owner that is not activated activates nothing"


# ── Containers refuse an owned view-model (R11.3, §5.3) ──────────────────────


Container = CompositeVM[ComponentVMBase] | GroupVM[ComponentVMBase]


@pytest.fixture(params=[CompositeVM, GroupVM], ids=["composite", "group"])
def container(request: pytest.FixtureRequest, family: Family) -> Iterator[Container]:
    created: Container = request.param(name="C", **family.services)
    created.add(family.leaf("X"))
    yield created


@pytest.mark.parametrize("helper", ["_member", "_own_member"])
def test_a_container_refuses_an_owned_view_model_before_any_change(
    family: Family, container: Container, helper: str
) -> None:
    """R11.3, spec/06 §4.2, spec/07; ADR-0236 §2.1 rule 2."""
    owner = family.leaf("O")
    owned = getattr(owner, helper)(family.leaf("M"))
    changes: list[object] = []
    container.on_collection_changed.subscribe(changes.append)
    operations: list[Callable[[], object]] = [
        lambda: container.add(owned),
        lambda: container.insert(0, owned),
        lambda: container.__setitem__(0, owned),
    ]
    for operation in operations:
        with pytest.raises(ValueError, match="already has an owner"):
            operation()
    assert (names(container.snapshot()), changes) == (["X"], [])
    assert (owned._parent, owned._member_owner) == (None, owner)


@pytest.mark.parametrize("kind", [CompositeVM, GroupVM])
def test_a_population_with_an_owned_view_model_fails_the_construct(
    family: Family, kind: type[Any]
) -> None:
    """R11.3, spec/06 §4.2."""
    owner = family.leaf("O")
    member = owner._member(family.leaf("M"))
    fresh = family.leaf("fresh")
    container = kind(name="C", children=lambda: [fresh, member], **family.services)
    with pytest.raises(ValueError, match="already has an owner"):
        container.construct()
    assert (container.status, len(container)) == (DESTRUCTED, 0)
    assert (fresh._parent, member._parent) == (None, None)
    assert (member.status, member._member_owner) == (DESTRUCTED, owner)


def test_an_aggregate_slot_refuses_a_member_and_does_not_dispose_it(family: Family) -> None:
    """R11.3, spec/08."""
    owner = family.leaf("O")
    member = owner._member(family.leaf("M"))
    aggregate = AggregateVM1(name="A", component_1=lambda: member, **family.services)
    with pytest.raises(ValueError, match="already has an owner"):
        aggregate.construct()
    assert (aggregate.component_1, member.status) == (None, DESTRUCTED)


def test_a_hierarchy_refuses_a_member(family: Family) -> None:
    """R11.3, spec/18: before anything is materialized."""
    owner = family.leaf("O")
    member = owner._member(Tree(family.hub, "M"))
    root = Tree(family.hub, "root")
    for operation in (root.add_child, root.reparent_child):
        with pytest.raises(ValueError, match="already has an owner"):
            operation(member)
    assert root.is_children_materialized is False
    result = root.attach_many(
        [member], key_of=lambda node: node.model, parent_key_of=lambda _: None
    )
    assert [rejection.reason for rejection in result.rejections] == [
        BatchAttachRejectionReason.ATTACHMENT_FAILED
    ]
    root._children_factory = lambda _node: [member]
    root.invalidate_children()
    with pytest.raises(ValueError, match="has an owner"):
        _ = root.children
    assert (member.parent, member._member_owner) == (None, owner)
