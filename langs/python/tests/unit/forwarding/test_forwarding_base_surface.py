"""Base-member coverage of the forwarding decorators (#1933).

``ForwardingComponentVM`` and ``ForwardingCompositeVM`` subclass the component
base, so a base member that reads instance state gives a wrong result or an
error on a decorator until someone overrides it (ADR-0151, ADR-0221). The tests
below fail when the base gains a member that a decorator neither defines nor
lists in ``ALLOWLIST`` with a reason, and when an allowlist entry goes stale.
"""

from __future__ import annotations

import pytest

from vmx.components.base import _ComponentVMBase
from vmx.forwarding.component import ForwardingComponentVM
from vmx.forwarding.composite import ForwardingCompositeVM

_STATIC = "static or class data; reads no instance state"
_OWNERSHIP = "routes through _ownership_identity (ADR-0151)"
_HOOK = "subclass hook; only the base lifecycle methods call it, and the decorators forward them"
_MACHINERY = (
    "lifecycle machinery that base methods call on self; "
    "the decorators override or forward those methods"
)
_REACTIVE = (
    "registered reactive state: a decorator registers its own names; its activation and "
    "disposal follow _ownership_identity, and its announcements go through "
    "_notify_property_changed, which forwards (R3.8, ADR-0221)"
)

# Base members that a decorator does not override, each with the reason it is safe.
ALLOWLIST: dict[str, str] = {
    "_walk_target": _STATIC,
    "_transition_children": _STATIC,
    "_dispose_owned_resource": _STATIC,
    "_is_settled": _STATIC,
    "_own": _OWNERSHIP,
    "_own_member": _OWNERSHIP,
    "_on_construct": _HOOK,
    "_on_destruct": _HOOK,
    "_on_dispose": _HOOK,
    "_complete_lifecycle_hook_after": _HOOK,
    "_raise_selection_inputs_changed": _MACHINERY,
    "_emit_selection_inputs": _MACHINERY,
    "_build_command": _MACHINERY,
    "_continue_reconstruct_with_construct_phase": _MACHINERY,
    "_continue_reconstruct_after_deferred_destruct": _MACHINERY,
    "_dispose_with_children": _MACHINERY,
    "_dispose_with_children_from": _MACHINERY,
    "_dispose_at_hook_boundary": _MACHINERY,
    "_with_member_cascade": _MACHINERY,
    "_invoke_lifecycle_hook": _MACHINERY,
    "_abandon_deferred_lifecycle_future": _MACHINERY,
    "_dispose_owned_resources": _MACHINERY,
    "_can_select_next": _MACHINERY,
    "_select_next": _MACHINERY,
    "_can_select_previous": _MACHINERY,
    "_select_previous": _MACHINERY,
    "_refuse_during_inline_cascade_locked": _MACHINERY,
    "_clear_in_flight": _MACHINERY,
    "_fail_in_flight": _MACHINERY,
    "_construct_commit_for_running_hook": _MACHINERY,
    "_mark_constructed_before_publication": _MACHINERY,
    "_start_lifecycle_future": _MACHINERY,
    "_take_lifecycle_waiters_locked": _MACHINERY,
    "_take_deferred_lifecycle_future": _MACHINERY,
    "_abandon_child_transition": _MACHINERY,
    "_await_deferred_completion": _MACHINERY,
    "_take_deferred_completion": _MACHINERY,
    "_complete_deferred_lifecycle": _MACHINERY,
    "_set_status": _MACHINERY,
    "_restore_status_after_publication_failure": _MACHINERY,
    "_enqueue_lifecycle_publication_locked": _MACHINERY,
    "_enqueue_lifecycle_action_locked": _MACHINERY,
    "_enqueue_locked": _MACHINERY,
    "_enqueue_waiter_completion_locked": _MACHINERY,
    "_drain_lifecycle_publications": _MACHINERY,
    "_await_lifecycle_publication": _MACHINERY,
    "_finish_terminal_publication": _MACHINERY,
    # Added to the base after #1933 was filed. Each is called only by base
    # methods (_run_transition, reconstruct) on self.
    "_admit_transition": _MACHINERY,
    "_admit_transition_locked": _MACHINERY,
    "_publish_transient": _MACHINERY,
    "_run_transition": _MACHINERY,
    "_run_transition_inline": _MACHINERY,
    "_schedule_background_transition": _MACHINERY,
    "_run_reconstruct_destruct": _MACHINERY,
    "_construct_hook": _MACHINERY,
    "_construct_members": _MACHINERY,
    "_has_members_to_construct": _MACHINERY,
    "_destruct_hook": _MACHINERY,
    "_take_next_stage": _MACHINERY,
    "_run_next_stage": _MACHINERY,
    "_log_late_failure": _MACHINERY,
    "_commit_settled": _MACHINERY,
    "_is_constructing": _MACHINERY,
    "_member_walk_done": _MACHINERY,
    "_on_destruct_pending": _MACHINERY,
    # A member belongs to the identity, which carries the flag (#2144).
    "_lifecycle_member": _REACTIVE,
    "_member": _REACTIVE,
    "_registered_members": _REACTIVE,
    # Registered reactive state (#2124). The three fields are class defaults
    # that the decorator's own record and flag replace on first use.
    "_reactive_state": _REACTIVE,
    "_reactive_activated": _REACTIVE,
    "_reactive_disposal_started": _REACTIVE,
    "_observable": _REACTIVE,
    "_signal": _REACTIVE,
    "_computed": _REACTIVE,
    "_memo": _REACTIVE,
    "_invalidate": _REACTIVE,
    "_change": _REACTIVE,
    # The command helpers own the command on the identity (#2139).
    "_relay_command": _REACTIVE,
    "_relay_command_of": _REACTIVE,
    "_async_relay_command": _REACTIVE,
    # A reaction belongs to the identity, which carries the flags; the base
    # lifecycle methods call the steps (#2149).
    "_effect": _REACTIVE,
    "_reaction": _REACTIVE,
    "_while_constructed": _REACTIVE,
    "_keyed_resource": _REACTIVE,
    "_follow_key": _REACTIVE,
    "_reaction_scope_open": _REACTIVE,
    "_reactions_paused": _REACTIVE,
    "_reaction_teardown_active": _REACTIVE,
    "_begin_disposal": _MACHINERY,
    "_start_reactions": _MACHINERY,
    "_stop_reactions": _MACHINERY,
    "_reactions_after": _MACHINERY,
    "_reaction_start_for_running_hook": _MACHINERY,
    # The cascade reaches the identity's children, not the decorator's (R4.1 step 2).
    "_reactive_children": _REACTIVE,
}

DECORATORS = [ForwardingComponentVM, ForwardingCompositeVM]


def _is_dunder(name: str) -> bool:
    return name.startswith("__") and name.endswith("__")


def _base_members() -> set[str]:
    """Every non-dunder name the component base defines itself."""
    return {name for name in vars(_ComponentVMBase) if not _is_dunder(name)}


def _defined_before_base(decorator: type) -> set[str]:
    """Names the decorator's own classes define, above the component base in its MRO."""
    names: set[str] = set()
    for klass in decorator.__mro__:
        if klass is _ComponentVMBase:
            break
        names.update(vars(klass))
    return names


@pytest.mark.parametrize("decorator", DECORATORS, ids=lambda cls: cls.__name__)
def test_every_base_member_is_overridden_or_allowlisted(decorator: type) -> None:
    missing = sorted(_base_members() - _defined_before_base(decorator) - set(ALLOWLIST))
    assert not missing, (
        f"{decorator.__name__} neither overrides nor allowlists these base members: "
        + ", ".join(missing)
    )


def test_every_allowlist_entry_names_a_base_member() -> None:
    stale = sorted(set(ALLOWLIST) - _base_members())
    assert not stale, "ALLOWLIST entries that are no longer base members: " + ", ".join(stale)
