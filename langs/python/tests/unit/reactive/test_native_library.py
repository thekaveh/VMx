"""Native nodes of the library classes that are no view-model (R15.1, R15.2), phase 3b.

With the internal switch on, a computed over a native property of a collection, a
form, a command or another library object is evaluated again and announced once
after each change (``tracks``), and an observer of the object's own notification
reads it fresh (``commits_first``). The other tests check one write per mutation,
list batches, commits inside an evaluation, and subclasses that change the
storage themselves. ``test_native_library_storage.py`` has the producer flush,
storage and disposal; ``test_library_refusals.py`` has the refusals of R5.7.
"""

from __future__ import annotations

import asyncio
import inspect
import logging
from collections.abc import Callable, Iterable
from datetime import timedelta
from functools import partial
from operator import attrgetter
from typing import Any

import pytest
import reactivex as rx
from reactivex.abc import DisposableBase
from reactivex.subject import BehaviorSubject, Subject

from tests.unit.reactive.library_support import (
    form_state,
    make_form,
    make_notification,
    make_pages,
    make_rows,
    make_searchable,
    make_token_pager,
    make_tree,
    pager_state,
    saved,
    token_state,
    view_state,
)
from tests.unit.reactive.native_support import Mirror, messages, probe
from tests.unit.reactive.support import RecordingFrame
from tests.unit.reactive.vm_support import Source, services
from vmx._reactive.graph import change, run_frame
from vmx.capabilities.choice_state import ChoiceState
from vmx.capabilities.expandable_state import ExpandableState
from vmx.capabilities.searchable_state import SearchableState
from vmx.collections.change_set import ChangeSet
from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.collections.keyed_serviced_observable_collection import KeyedServicedObservableCollection
from vmx.collections.observable_dictionary import ObservableDictionary
from vmx.collections.observable_list import ObservableList, ReadOnlyObservableList
from vmx.collections.paged_composition import PagedComposition
from vmx.collections.selection_set import SelectionSet
from vmx.collections.serviced_observable_collection import ServicedObservableCollection
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.filtered_composite_vm import FilteredCompositeVM
from vmx.composites.scored_filtered_composite_vm import ScoredFilteredCompositeVM
from vmx.dialogs.modal_vm import ModalVM
from vmx.forms.form_vm import FormVM
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.notifications.confirmation_vm import ConfirmationVM
from vmx.notifications.notification_reaction import NotificationReaction
from vmx.notifications.notification_vm import NotificationVM
from vmx.properties.derived import from_one
from vmx.services.message_hub import MessageHub
from vmx.state.discriminator_vm import DiscriminatorVM

pytestmark = pytest.mark.usefixtures("native_tracking")

Step = Callable[[], object]


def tracks(read: Callable[[], Any], *steps: Step) -> None:
    """After each step, a computed over *read* is current, and announced once if it changed."""
    hub = MessageHub()
    reader = probe(hub, read)
    log = messages(hub, "probe")
    for number, step in enumerate(steps):
        before = read()
        log.clear()
        step()
        after = read()
        assert log == ([] if before == after else ["probe.value"]), (number, before, after)
        assert reader.value == after, number


def commits_first(
    read: Callable[[], Any], streams: Iterable[rx.Observable[Any]], *steps: Step
) -> None:
    """Each observer of *streams* reads a computed over *read* fresh, in every step."""
    reader = probe(MessageHub(), read)
    seen: list[tuple[Any, Any]] = []
    for stream in streams:
        stream.subscribe(lambda _value: seen.append((reader.value, read())))
    for number, step in enumerate(steps):
        seen.clear()
        step()
        assert seen, number
        assert all(computed == direct for computed, direct in seen), (number, seen)


# ── ExpandableState ──────────────────────────────────────────────────────────


def test_expandable_state_tracks() -> None:
    """R15.1: is_expanded, can_expand() and can_collapse() read one node."""
    expansion = ExpandableState()
    for query in (
        partial(getattr, expansion, "is_expanded"),
        expansion.can_expand,
        expansion.can_collapse,
    ):
        tracks(
            query,
            expansion.expand,
            expansion.expand,
            expansion.collapse,
            expansion.toggle_expansion,
            lambda: expansion.set_expanded(False),
            expansion.expand_command.execute,
            expansion.collapse,
        )


def test_expandable_state_commits_first() -> None:
    """R15.2: an is_expanded_changed observer reads a computed over the new value."""
    expansion = ExpandableState()
    commits_first(
        lambda: expansion.is_expanded,
        [expansion.is_expanded_changed],
        expansion.expand,
        expansion.collapse,
    )


# ── DiscriminatorVM ──────────────────────────────────────────────────────────


def test_discriminator_vm_tracks() -> None:
    """R15.1: active_key, is_active() and modal_depth."""
    state = DiscriminatorVM("a")
    tracks(partial(state.is_active, "b"), *(partial(state.set_active_key, key) for key in "ba"))
    tracks(
        lambda: (state.active_key, state.modal_depth),
        lambda: state.set_active_key("b"),
        lambda: state.modal_open("m"),
        lambda: state.modal_open("m2"),
        state.modal_close,
        lambda: state.set_active_key("a"),
    )


def test_discriminator_vm_commits_first() -> None:
    """R15.2: an active_changed observer reads the new key and the new depth."""
    state = DiscriminatorVM("a")
    commits_first(
        lambda: (state.active_key, state.modal_depth),
        [state.active_changed],
        lambda: state.modal_open("m"),
        state.modal_close,
        lambda: state.modal_open("m"),
        lambda: state.set_active_key("b"),
    )


def test_discriminator_vm_modal_depth_is_committed_without_an_emission() -> None:
    """R15.2, step 3: each call that changes only modal_depth announces a dependent once."""
    state = DiscriminatorVM("a")
    emitted: list[str] = []
    state.active_changed.subscribe(emitted.append)
    tracks(
        lambda: state.modal_depth,
        lambda: state.modal_open("a"),
        state.modal_close,
        lambda: state.modal_open("a"),
        state.clear_modals,
        state.clear_modals,
        lambda: state.modal_open("a"),
        lambda: state.set_active_key("a"),
    )
    assert emitted == []


# ── FormVM ───────────────────────────────────────────────────────────────────


def test_form_vm_tracks() -> None:
    """R15.1: every query of a form follows set_model(), reset() and a deny."""
    form = make_form()
    tracks(
        lambda: form_state(form),
        lambda: form.set_model(2),
        lambda: form.set_model(-2),
        lambda: form.set_model(-2),
        form.deny_command.execute,
        lambda: form.reset(-7),
        lambda: form.reset(3),
    )


@pytest.mark.parametrize("resets", [False, True])
@pytest.mark.parametrize(
    "name", ["model", "snapshot", "is_dirty", "errors", "is_valid", "is_approving", "field_error"]
)
async def test_form_vm_tracks_each_property(name: str, resets: bool) -> None:
    """R15.1: a computed over one property alone is current after each change of the form."""
    form = make_form(reset_on_approved=(lambda value: value + 10) if resets else None)

    def read(form: Any = form) -> Any:
        return form.field_error("value") if name == "field_error" else getattr(form, name)

    reader = probe(MessageHub(), read)
    for change_form in (partial(form.set_model, -2), partial(form.set_model, 5)):
        change_form()
        assert reader.value == read()
    await form.approve_async()
    assert reader.value == read()
    form.reset(-1)
    assert reader.value == read()


def test_form_vm_commits_first() -> None:
    """R15.2: errors_changed, can_execute_changed and hub observers read the committed form."""
    hub = MessageHub()
    form = make_form(hub, strict=True)
    commits_first(
        lambda: form_state(form),
        [form.errors_changed, form.approve_command.can_execute_changed, hub.messages],
        lambda: form.set_model(-2),
        lambda: form.set_model(4),
        form.deny_command.execute,
        lambda: form.reset(-5),
    )


async def test_form_vm_approval_tracks_and_commits_first() -> None:
    """R15.2: the admission and the settlement are one write each; the persister sees the first."""
    hub = MessageHub()
    during: list[tuple[Any, Any]] = []
    form = make_form(reset_on_approved=lambda value: value + 10)

    async def persist(_model: int) -> None:
        during.append((reader.value, form_state(form)))

    form._persister = persist
    form.set_model(5)
    reader = probe(hub, lambda: form_state(form))
    log = messages(hub, "probe")
    seen: list[tuple[Any, Any]] = []
    form.approve_command.can_execute_changed.subscribe(
        lambda _value: seen.append((reader.value, form_state(form)))
    )
    form.on_approved.subscribe(lambda _value: seen.append((reader.value, form_state(form))))
    assert await form.try_approve_async()
    assert log == ["probe.value", "probe.value"]
    assert reader.value == form_state(form) == (15, 15, False, {}, True, None, False)
    assert len(seen) == 3
    assert all(computed == direct for computed, direct in [*during, *seen])


async def test_form_vm_a_failed_approval_commits_is_approving() -> None:
    """R15.2: the failure settlement announces is_approving and nothing else."""
    hub = MessageHub()

    async def fail(_model: int) -> None:
        raise ValueError("refused")

    form = make_form(persister=fail)
    reader = probe(hub, lambda: form.is_approving)
    others = probe(hub, lambda: (form.model, form.snapshot, form.errors), "others")
    log = messages(hub, "probe", "others")
    evaluations = others.evaluations
    with pytest.raises(ValueError, match="refused"):
        await form.approve_async()
    assert log == ["probe.value", "probe.value"]
    assert reader.value is False
    assert others.evaluations == evaluations


async def test_form_vm_an_interrupted_admission_commits_is_approving_again() -> None:
    """R15.2: an admission that a listener interrupts leaves no dependent stale."""
    form = make_form()
    reader = probe(MessageHub(), lambda: form.is_approving)

    def interrupt(_value: object) -> None:
        if form.is_approving:
            assert reader.value is True
            raise KeyboardInterrupt

    form.approve_command.can_execute_changed.subscribe(interrupt)
    coroutine = form.approve_async()
    with pytest.raises(KeyboardInterrupt):
        coroutine.send(None)
    assert form.is_approving is False
    assert reader.value is False


def test_form_vm_a_nested_update_commits_with_the_outermost_delivery() -> None:
    """Step 3: a dependent is announced once, after the messages of the outermost update.

    The nested update stores its model inside the validator of the outer one;
    the validator already reads it fresh.
    """
    hub = MessageHub()
    inside: list[tuple[int, int]] = []

    def validate(value: int) -> str | None:
        if value == 5:
            form.set_model(7)
            inside.append((reader.value, form.model))
        return None

    form: FormVM[int] = FormVM(1, saved, hub, validators={"value": validate})
    reader = probe(hub, lambda: form.model)
    log = messages(hub, "FormVM", "probe")
    form.set_model(5)
    assert form.model == 7
    assert inside == [(7, 7)]
    assert log == ["FormVM.model", "probe.value"]


def test_form_vm_a_write_by_a_validator_is_announced_after_the_forms_messages() -> None:
    """R15.2: the whole update holds the drain, its callbacks included."""
    hub = MessageHub()
    mirror = Mirror(hub)

    def validate(value: int) -> str | None:
        mirror.set(copy=value)
        return None

    form: FormVM[int] = FormVM(1, saved, hub, validators={"value": validate})
    log = messages(hub)
    form.set_model(5)
    assert log == ["FormVM.model", "mirror.copy"]


def test_form_vm_an_abandoned_nested_approval_commits_is_approving_again() -> None:
    """R15.2: an observer failure releases the nested approval, and its admission with it."""

    async def body() -> None:
        def validate(value: int) -> str | None:
            if value == 5:
                form.approve_command.execute()
            return "five" if value == 5 else None

        form: FormVM[int] = FormVM(1, saved, validators={"value": validate})
        reader = probe(MessageHub(), lambda: form.is_approving)

        def fail(_errors: object) -> None:
            assert reader.value is form.is_approving is True
            raise ValueError("observer")

        form.errors_changed.subscribe(fail)
        with pytest.raises(ValueError, match="observer"):
            form.set_model(5)
        assert reader.value is form.is_approving is False

    asyncio.run(body())


def test_form_vm_a_nested_approval_commits_its_admission() -> None:
    """R15.2: an approval admitted inside set_model() commits is_approving there."""

    async def body() -> None:
        hub = MessageHub()
        pending: list[asyncio.Task[bool]] = []
        inside: list[tuple[bool, bool]] = []

        def validate(value: int) -> str | None:
            if value == 5:
                form.approve_command.execute()
                inside.append((reader.value, form.is_approving))
            return None

        form: FormVM[int] = FormVM(1, saved, hub, validators={"value": validate})
        reader = probe(hub, lambda: form.is_approving)
        form.set_model(5)
        assert inside == [(True, True)]
        assert reader.value is form.is_approving is True
        await asyncio.sleep(0)
        await asyncio.sleep(0)
        assert reader.value is form.is_approving is False
        assert pending == []

    asyncio.run(body())


def test_form_vm_disposal_announces_an_approval_in_flight() -> None:
    """R15.1: a disposed form is not approving; its nodes are dropped after that commit."""

    async def body() -> None:
        hub = MessageHub()
        gate = asyncio.Event()

        async def persist(_model: int) -> None:
            await gate.wait()

        form = make_form(persister=persist)
        reader = probe(hub, lambda: form.is_approving)
        form.approve_command.execute()
        assert reader.value is True
        log = messages(hub, "probe")
        form.dispose()
        assert log == ["probe.value"]
        assert reader.value is False
        gate.set()
        await asyncio.sleep(0)
        await asyncio.sleep(0)
        assert form._native_nodes == {}

    asyncio.run(body())


# ── DerivedProperty ──────────────────────────────────────────────────────────


def test_derived_property_tracks() -> None:
    """R15.1: value."""
    source = BehaviorSubject(1)
    derived = from_one(source, lambda value: value * 2)
    tracks(
        lambda: derived.value,
        lambda: source.on_next(2),
        lambda: source.on_next(2),
        lambda: source.on_next(3),
    )


def test_derived_property_commits_first() -> None:
    """R15.2: a value_changed observer reads a computed over the new value."""
    source = BehaviorSubject(1)
    derived = from_one(source, lambda value: value * 2)
    commits_first(lambda: derived.value, [derived.value_changed], lambda: source.on_next(2))


def test_derived_property_a_dependent_recovers_at_the_first_value() -> None:
    """Step 3: the first source value emits nothing, but it is a commit."""
    source: Subject[int] = Subject()
    derived = from_one(source, lambda value: value * 2)
    hub = MessageHub()
    emitted: list[int] = []
    derived.value_changed.subscribe(emitted.append)
    reader = probe(hub, lambda: derived.value)
    with pytest.raises(RuntimeError, match="no value yet"):
        _ = reader.value
    log = messages(hub, "probe")
    source.on_next(4)
    assert log == ["probe.value"]
    assert reader.value == 8
    assert emitted == []


def test_derived_property_values_delivers_after_the_commit_and_before_the_drain() -> None:
    """R15.2: also for the first value, which value_changed does not emit."""
    source: Subject[int] = Subject()
    derived = from_one(source, lambda value: value * 2)
    hub = MessageHub()
    reader = probe(hub, lambda: derived.value)
    log = messages(hub, "probe")
    derived.values.subscribe(lambda value: log.append(f"{value}, reader {reader.value}"))

    source.on_next(1)
    source.on_next(2)
    assert log == ["2, reader 2", "probe.value", "4, reader 4", "probe.value"]


def test_derived_property_an_observer_failure_does_not_reach_the_source(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.10: a source causes the write, so a failure of its drain is stream-fed."""
    source = BehaviorSubject(1)
    derived = from_one(source, lambda value: value)
    reader = probe(MessageHub(), lambda: derived.value)

    def fail(_name: str) -> None:
        raise ValueError("observer")

    reader._property_changed_subject.subscribe(fail)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive.graph"):
        source.on_next(2)
        source.on_next(3)
    assert reader.value == 3
    assert [type(record.exc_info[1]) for record in caplog.records if record.exc_info] == [
        ValueError,
        ValueError,
    ]


def test_derived_property_a_transform_records_nothing_in_the_frame_of_the_source() -> None:
    """R5.8: a frame that makes the source emit does not record what the transform reads."""
    source = BehaviorSubject(1)
    expansion = ExpandableState()
    derived = from_one(source, lambda value: (value, expansion.is_expanded))
    frame = RecordingFrame()
    run_frame(frame, lambda: source.on_next(2), evaluation=False)
    assert derived.value == (2, False)
    assert frame.sources == []


def test_derived_property_a_value_inside_an_evaluation_commits_after_it() -> None:
    """R15.2: a source that emits inside an evaluation leaves no dependent stale."""
    source = BehaviorSubject(1)
    derived = from_one(source, lambda value: value)
    hub = MessageHub()
    reader = probe(hub, lambda: derived.value)

    def emit() -> int:
        source.on_next(5)
        return 0

    other = probe(hub, emit, "other")
    assert other.value == 0
    assert reader.value == derived.value == 5


# ── SearchableState ──────────────────────────────────────────────────────────


def test_searchable_state_tracks() -> None:
    """R15.1: search_term; filtered is a stream."""
    search = make_searchable()

    def assign(term: str) -> Step:
        return lambda: setattr(search, "search_term", term)

    tracks(lambda: search.search_term, assign("o"), assign("o"), assign("tw"), search.search)


def test_searchable_state_commits_first() -> None:
    """R15.2: the recompute that a new term causes delivers after the commit."""
    search = make_searchable()
    commits_first(
        lambda: search.search_term,
        [search.filtered],
        lambda: setattr(search, "search_term", "o"),
    )


def test_searchable_state_disposal_announces_the_empty_term() -> None:
    """R15.1: a disposed helper reads an empty term, and then records nothing."""
    search = make_searchable()
    search.search_term = "o"
    hub = MessageHub()
    reader = probe(hub, lambda: search.search_term)
    log = messages(hub, "probe")
    search.dispose()
    assert log == ["probe.value"]
    assert reader.value == ""


def test_searchable_state_a_failed_construction_in_an_evaluation_releases_the_source() -> None:
    """ADR-0232: the constructor releases its source also where dispose() is refused (R5.7)."""
    source: Subject[object] = Subject()
    calls: list[int] = []

    def items() -> list[str]:
        calls.append(1)
        if len(calls) > 1:
            raise ValueError("items")
        return []

    def build() -> object:
        return SearchableState(items, lambda _item, _term: True, source_changes=source)

    reader = probe(MessageHub(), build)
    with pytest.raises(ValueError, match="items"):
        _ = reader.value
    assert not source.observers


# ── PagedComposition ─────────────────────────────────────────────────────────


def _assign(target: object, name: str, value: object) -> Step:
    return lambda: setattr(target, name, value)


def test_paged_composition_tracks() -> None:
    """R15.1: every announced property and count, over an observed and a plain source."""
    observed: ObservableList[int] = ObservableList()
    for value in range(7):
        observed.append(value)
    plain = list(range(5))
    for source in (observed, lambda: plain):
        pager: PagedComposition[int] = PagedComposition(source, 2)
        tracks(
            lambda pager=pager: pager_state(pager),  # type: ignore[misc]
            pager.move_to_next_page,
            pager.move_to_last_page,
            pager.move_to_last_page,
            pager.move_to_previous_page,
            pager.move_to_first_page,
            _assign(pager, "current_page_index", 2),
            _assign(pager, "page_size", 3),
            _assign(pager, "page_size", 0),
            _assign(pager, "page_size", 2),
        )
    del plain[1:]
    tracks(lambda: pager_state(pager), pager.refresh)


@pytest.mark.parametrize(
    "name", ["page_size", "current_page_index", "page_count", "is_paging_enabled", "items", "count"]
)
def test_paged_composition_tracks_each_property(name: str) -> None:
    """R15.1: a computed over one property alone is current after each change."""
    values = list(range(7))
    pager: PagedComposition[int] = PagedComposition(lambda: values, 2)
    steps: list[Step] = [
        pager.move_to_last_page,
        _assign(pager, "page_size", 4),
        _assign(pager, "page_size", 0),
        _assign(pager, "page_size", 2),
        _assign(pager, "current_page_index", 3),
    ]
    tracks(lambda: getattr(pager, name), *steps)

    def shrink() -> None:
        del values[2:]
        pager.refresh()

    reader = probe(MessageHub(), lambda: getattr(pager, name))
    shrink()
    assert reader.value == getattr(pager, name)


def test_paged_composition_commits_first() -> None:
    """R15.2: every property notification follows the commit of all nodes that changed."""
    source: ObservableList[int] = ObservableList()
    for value in range(7):
        source.append(value)
    pager = PagedComposition(source, 2)
    commits_first(
        lambda: pager_state(pager),
        [pager.on_property_changed],
        pager.move_to_last_page,
        _assign(pager, "page_size", 5),
        lambda: source.replace_all([1, 2]),
        _assign(pager, "page_size", 1),
        _assign(pager, "current_page_index", 1),
        pager.refresh,
    )


def test_paged_composition_a_page_size_change_announces_a_dependent_once() -> None:
    """R15.2: five published names, one write."""
    pager = PagedComposition(list(range(7)), 2)
    pager.move_to_last_page()
    hub = MessageHub()
    reader = probe(hub, lambda: pager_state(pager))
    log = messages(hub, "probe")
    names: list[str] = []
    pager.on_property_changed.subscribe(names.append)
    evaluations = reader.evaluations
    pager.page_size = 5
    assert len(names) == 5
    assert log == ["probe.value"]
    assert reader.evaluations == evaluations + 1


def test_paged_composition_a_failing_clamp_leaves_no_dependent_stale() -> None:
    """R15.2: page_size commits where it is stored, before the clamp reads the source."""
    failing = [False]

    def source() -> list[int]:
        if failing[0]:
            raise ValueError("source")
        return [1, 2, 3]

    pager: PagedComposition[int] = PagedComposition(source, 2)
    reader = probe(MessageHub(), lambda: pager.page_size)
    failing[0] = True
    with pytest.raises(ValueError, match="source"):
        pager.page_size = 1
    assert reader.value == pager.page_size == 1


# ── TokenPagedComposition ────────────────────────────────────────────────────


async def test_token_paged_composition_tracks() -> None:
    """R15.1: items, current_token and has_more; a page without items commits too."""
    pages = make_pages()
    pager = make_token_pager(pages)
    hub = MessageHub()
    reader = probe(hub, lambda: token_state(pager))
    log = messages(hub, "probe")
    for expected in ((["a"], 1, True), (["a", "b"], 2, True), (["a", "b"], None, False)):
        log.clear()
        await pager.load_more_command.execute_async()
        assert log == ["probe.value"]
        assert reader.value == expected
    pages[None] = (["z"], 9)
    log.clear()
    await pager.refresh_command.execute_async()
    assert log == ["probe.value"]
    assert reader.value == (["z"], 9, True)


async def test_token_paged_composition_commits_first() -> None:
    """R15.2: the collection and property observers read the committed page."""
    pager = make_token_pager(make_pages())
    reader = probe(MessageHub(), lambda: token_state(pager))
    seen: list[tuple[Any, Any]] = []
    for stream in (pager.on_collection_changed, pager.on_property_changed):
        stream.subscribe(lambda _value: seen.append((reader.value, token_state(pager))))
    for command in (pager.load_more_command, pager.load_more_command, pager.refresh_command):
        seen.clear()
        await command.execute_async()
        assert seen
        assert all(computed == direct for computed, direct in seen)


async def test_token_paged_composition_restore_and_reset_commit_once_and_first() -> None:
    """R15.1, R15.2: each call is one write, and its observers read the committed state."""
    pager = make_token_pager(make_pages())
    hub = MessageHub()
    reader = probe(hub, lambda: token_state(pager))
    log = messages(hub, "probe")
    seen: list[tuple[Any, Any]] = []
    for stream in (pager.on_collection_changed, pager.on_property_changed):
        stream.subscribe(lambda _value: seen.append((reader.value, token_state(pager))))
    steps: list[tuple[Callable[[], None], tuple[Any, ...], int]] = [
        (lambda: pager.restore(["z"], 9), (["z"], 9, True), 4),
        (pager.reset, ([], None, True), 4),
        (lambda: pager.restore([], None), ([], None, False), 3),
    ]
    for step, expected, deliveries in steps:
        log.clear()
        seen.clear()
        step()
        assert log == ["probe.value"]
        assert seen == [(expected, expected)] * deliveries


async def test_token_paged_composition_an_observer_failure_does_not_fail_the_load(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.10: the load reports through its task, so a failure of the drain is stream-fed."""
    pager = make_token_pager(make_pages())
    reader = probe(MessageHub(), lambda: pager.items)

    def fail(_name: str) -> None:
        raise ValueError("observer")

    reader._property_changed_subject.subscribe(fail)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive.graph"):
        await pager.load_more_command.execute_async()
    assert pager.items == ["a"]
    assert caplog.records


# ── The serviced collections ─────────────────────────────────────────────────


def _serviced_steps(items: Any) -> list[Step]:
    """Every mutation of a serviced collection of strings, mixins included."""
    return [
        lambda: items.append("a"),
        lambda: items.insert(0, "b"),
        lambda: items.append("d"),
        lambda: items.__iadd__(["e"]),
        lambda: items.replace(0, "B"),
        lambda: items.__setitem__(1, "A"),
        lambda: items.__setitem__(slice(1, 3), ["x", "y", "z"]),
        lambda: items.__delitem__(0),
        lambda: items.__delitem__(slice(0, 1)),
        lambda: items.move(0, 1),
        items.reverse,
        lambda: items.remove("y"),
        lambda: items.remove_at(0),
        lambda: items.pop(),
        lambda: items.replace_all(["p", "q"]),
        items.clear,
    ]


def _contents(items: Any) -> tuple[Any, ...]:
    return (
        len(items),
        list(items),
        items.snapshot(),
        items[0] if items else None,
        items[:1],
        "a" in items,
    )


QUERIES: list[Callable[[Any], Any]] = [
    len,
    list,
    lambda items: items.snapshot(),
    lambda items: items[:],
    lambda items: "a" in items,
    _contents,
]


def test_serviced_observable_collection_tracks() -> None:
    """R15.1: len(), iteration, item access, ``in`` and snapshot() after every mutation."""
    items: ServicedObservableCollection[str] = ServicedObservableCollection()
    for query in QUERIES:
        tracks(lambda query=query: query(items), *_serviced_steps(items))  # type: ignore[misc]
    reader = probe(MessageHub(), lambda: _contents(items))
    items.extend(["a", "b"])
    assert reader.value == _contents(items)


def test_serviced_observable_collection_commits_first() -> None:
    """R15.2: local and hub observers read the committed contents."""
    hub: MessageHub[Any] = MessageHub()
    items: ServicedObservableCollection[str] = ServicedObservableCollection(hub)
    commits_first(
        lambda: _contents(items),
        [items.on_collection_changed, hub.messages],
        *_serviced_steps(items),
    )


def test_keyed_serviced_observable_collection_tracks() -> None:
    """R15.1: the shared queries, get() and contains_key(), after every mutation."""
    items: KeyedServicedObservableCollection[str, str] = KeyedServicedObservableCollection(
        lambda item: item.lower()
    )
    tracks(
        lambda: _contents(items),
        *_serviced_steps(items),
        lambda: items.extend(["r", "s"]),
        lambda: items.upsert("k"),
        lambda: items.upsert("K"),
        lambda: items.delete("k"),
        lambda: items.delete("k"),
    )
    items.append("n")
    for query in (
        lambda: items.get("k"),
        lambda: items.contains_key("k"),
        lambda: len(items),
    ):
        tracks(query, lambda: items.upsert("k"), lambda: items.upsert("K"), items.clear)


def test_keyed_serviced_observable_collection_commits_first() -> None:
    """R15.2: local and hub observers read the committed contents and keys."""
    hub: MessageHub[Any] = MessageHub()
    items: KeyedServicedObservableCollection[str, str] = KeyedServicedObservableCollection(
        lambda item: item.lower(), hub
    )
    commits_first(
        lambda: (_contents(items), items.get("k"), items.contains_key("a")),
        [items.on_collection_changed, hub.messages],
        *_serviced_steps(items),
        lambda: items.upsert("k"),
        lambda: items.upsert("K"),
        lambda: items.delete("k"),
    )


def test_serviced_observable_collection_a_subclass_that_edits_the_storage_is_followed() -> None:
    """R15.2: the emission is the publication point, whoever changed the storage."""

    class Sorted(ServicedObservableCollection[int]):
        def sort(self) -> None:
            self._items.sort()
            self._emit(CollectionChangedMessage.for_reset(self))

        def append(self, value: int) -> None:
            super().append(value * 10)

    items = Sorted()
    commits_first(
        lambda: list(items),
        [items.on_collection_changed],
        lambda: items.append(2),
        lambda: items.append(1),
        items.sort,
    )
    assert list(items) == [10, 20]


# ── ObservableList ───────────────────────────────────────────────────────────


def _list_steps(items: ObservableList[str]) -> list[Step]:
    return [
        lambda: items.add("a"),
        lambda: items.append("b"),
        lambda: items.insert(0, "c"),
        lambda: items.replace(0, "C"),
        lambda: items.remove("a"),
        lambda: items.remove("missing"),
        lambda: items.remove_at(-1),
        lambda: items.replace_all(["x", "a"]),
        items.clear,
        items.clear,
    ]


def test_observable_list_tracks() -> None:
    """R15.1: count, len(), iteration, item access and ``in``, also through a read-only view."""
    items: ObservableList[str] = ObservableList()
    view = ReadOnlyObservableList(items)
    for query in (
        lambda: items.count,
        lambda: len(items),
        lambda: list(items),
        lambda: items[:],
        lambda: "a" in items,
        lambda: view.count,
        lambda: "a" in view,
        lambda: (len(view), list(view), view[:]),
    ):
        tracks(query, *_list_steps(items))


def test_observable_list_commits_first() -> None:
    """R15.2: each of the six streams delivers after the commit."""
    items: ObservableList[str] = ObservableList()
    streams: list[rx.Observable[Any]] = [
        items.on_item_added,
        items.on_item_removed,
        items.on_item_replaced,
        items.on_reset,
        items.on_collection_changed,
        items.on_property_changed,
    ]
    steps = _list_steps(items)
    commits_first(lambda: list(items), streams, *steps[:5], *steps[6:9])


def test_observable_list_a_batch_keeps_reads_fresh_and_settles_once_at_its_close() -> None:
    """R15.2: each mutation in a batch commits; the outermost close settles, after its Reset."""
    items: ObservableList[int] = ObservableList()
    hub = MessageHub()
    reader = probe(hub, lambda: list(items))
    log: list[str] = []
    items.on_reset.subscribe(lambda _value: log.append(f"reset:{reader.value}"))
    reader._property_changed_subject.subscribe(log.append)
    with items.batch_update():
        with items.batch_update():
            items.append(1)
            assert reader.value == [1]
            items.replace_all([2, 3])
            assert reader.value == [2, 3]
        items.remove(2)
        assert reader.value == [3]
        items.replace(0, 4)
        assert reader.value == [4]
        assert log == []
    assert log == ["reset:[4]", "value"]


def test_observable_list_a_write_inside_a_batch_is_announced_at_once() -> None:
    """R6.7, R15.2: a write of user code is its own write, with the commits before it."""
    items: ObservableList[int] = ObservableList()
    hub = MessageHub()
    source = Source(hub)
    probe(hub, lambda: len(items))
    log = messages(hub, "source", "probe")
    with items.batch_update():
        source.set(n=2)
        assert log == ["source.n"]
        items.append(1)
        source.set(n=3)
        assert log == ["source.n", "source.n", "probe.value"]
    assert log == ["source.n", "source.n", "probe.value"]


def test_observable_list_a_batch_that_restores_the_contents_announces_nothing() -> None:
    """R7.2, R15.2: the settled value did not change."""
    items: ObservableList[int] = ObservableList()
    hub = MessageHub()
    probe(hub, lambda: list(items))
    log = messages(hub, "probe")
    with items.batch_update():
        items.append(1)
        items.clear()
    assert log == []


def test_observable_list_a_disposal_inside_a_batch_settles_what_the_batch_committed() -> None:
    """R15.2: a batch that emits nothing leaves no write open."""
    items: ObservableList[int] = ObservableList()
    hub = MessageHub()
    reader = probe(hub, lambda: list(items))
    log = messages(hub, "probe")
    with items.batch_update():
        items.append(1)
        items.dispose()
    assert log == ["probe.value"]
    assert reader.value == [1]


def test_observable_list_a_batch_closed_by_a_helper_that_emits_nothing_settles() -> None:
    """R15.2: the close settles also when a subclass keeps the notification back."""

    class Quiet(ObservableList[int]):
        def _notify(self, deliver: Callable[[], None], count_changed: bool) -> None:
            pass

    items = Quiet()
    hub = MessageHub()
    reader = probe(hub, lambda: list(items))
    log = messages(hub, "probe")
    with items.batch_update():
        items.append(1)
    assert log == ["probe.value"]
    assert reader.value == [1]


# ── SelectionSet ─────────────────────────────────────────────────────────────


def _selection_steps(selection: SelectionSet[str]) -> list[Step]:
    return [
        lambda: selection.add("a"),
        lambda: selection.toggle("b"),
        lambda: selection.toggle("b"),
        lambda: selection.add_range(["c", "d"]),
        lambda: selection.replace(["d", "e", "a"]),
        lambda: selection.retain(lambda key: key != "e"),
        lambda: selection.remove("a"),
        selection.clear,
    ]


def test_selection_set_tracks() -> None:
    """R15.1: items, count and contains(), outside the R15.1 table (#2168)."""
    selection: SelectionSet[str] = SelectionSet()
    for query in (
        lambda: selection.items,
        lambda: selection.count,
        lambda: selection.contains("a"),
    ):
        tracks(query, *_selection_steps(selection), lambda: selection.remove("a"))


def test_selection_set_commits_first() -> None:
    """R15.2: a change made while a value is delivered commits before its own value waits."""
    selection: SelectionSet[str] = SelectionSet()
    commits_first(lambda: selection.items, [selection.changed], *_selection_steps(selection))
    reader = probe(MessageHub(), lambda: selection.items)
    seen: list[tuple[str, ...]] = []

    def follow(items: tuple[str, ...]) -> None:
        if items == ("a",):
            selection.add("b")
            seen.append(reader.value)

    selection.changed.subscribe(follow)
    selection.add("a")
    assert seen == [("a", "b")]


# ── ChoiceState ──────────────────────────────────────────────────────────────


def test_choice_state_tracks() -> None:
    """R15.1: current and options, outside the R15.1 table (#2168)."""
    choice = ChoiceState("abc", enabled=lambda value: value != "c")
    for query in (lambda: choice.current, lambda: choice.options):
        tracks(
            query,
            lambda: choice.select("b"),
            lambda: choice.select_command.execute("a"),
            lambda: choice.select("c"),
        )


def test_choice_state_commits_first() -> None:
    """R15.2: a change made while a value is delivered commits before its own value waits."""
    choice = ChoiceState("abc")
    commits_first(
        lambda: choice.current,
        [choice.current_changed],
        lambda: choice.select("b"),
        lambda: choice.select("a"),
    )
    reader = probe(MessageHub(), lambda: choice.current)
    seen: list[str] = []

    def follow(value: str) -> None:
        if value == "b":
            choice.select("c")
            seen.append(reader.value)

    choice.current_changed.subscribe(follow)
    choice.select("b")
    assert seen == ["c"]


# ── ChangeSet ────────────────────────────────────────────────────────────────


def test_change_set_tracks() -> None:
    """R15.1: count and is_empty, outside the R15.1 table (#2168)."""
    changes: ChangeSet[str] = ChangeSet()
    tracks(
        lambda: (changes.count, changes.is_empty),
        lambda: changes.mark_added("a"),
        lambda: changes.mark_changed("a"),
        lambda: changes.mark_changed("b"),
        lambda: changes.mark_removed("a"),
        lambda: changes.mark_removed("b"),
        changes.take,
        changes.take,
    )


def test_change_set_commits_first() -> None:
    """R15.2: a pending observer reads the committed number of keys, with no lock held."""
    changes: ChangeSet[str] = ChangeSet()
    commits_first(
        lambda: (changes.count, changes.is_empty),
        [changes.pending],
        lambda: changes.mark_added("a"),
    )


def test_change_set_a_mark_that_keeps_the_number_of_keys_evaluates_nothing() -> None:
    """R15.2: only a change of the number of keys is a commit."""
    changes: ChangeSet[str] = ChangeSet()
    changes.mark_added("a")
    reader = probe(MessageHub(), lambda: changes.count)
    evaluations = reader.evaluations
    changes.mark_changed("a")
    assert reader.evaluations == evaluations


# ── ObservableDictionary ─────────────────────────────────────────────────────


def _dictionary_steps(entries: ObservableDictionary[str, int, str]) -> list[Step]:
    return [
        lambda: entries.add("a", 1, "one"),
        lambda: entries.add("a", 2, "two"),
        lambda: entries.__setitem__(("b", 1), "three"),
        lambda: entries.__setitem__(("a", 1), "ONE"),
        lambda: entries.remove("a", 2),
        lambda: entries.__delitem__(("a", 1)),
        entries.clear,
    ]


def _or_none(read: Callable[[], Any]) -> Any:
    try:
        return read()
    except KeyError:
        return None


DICTIONARY_QUERIES: list[Callable[[ObservableDictionary[str, int, str]], Any]] = [
    lambda entries: entries.count,
    len,
    list,
    lambda entries: list(entries.items()),
    lambda entries: entries.contains_key("a", 1),
    lambda entries: ("a", 1) in entries,
    lambda entries: entries.try_get_value("a", 1),
    lambda entries: _or_none(lambda: entries.get("a", 1)),
    lambda entries: _or_none(lambda: entries["a", 1]),
    lambda entries: list(entries.keys1),
    lambda entries: entries.keys2.count,
    lambda entries: (entries.count, list(entries.keys1), list(entries.keys2)),
]


@pytest.mark.parametrize("query", DICTIONARY_QUERIES)
def test_observable_dictionary_tracks(
    query: Callable[[ObservableDictionary[str, int, str]], Any],
) -> None:
    """R15.1: every query of the entries, and the two key views."""
    entries: ObservableDictionary[str, int, str] = ObservableDictionary()
    tracks(lambda: query(entries), *_dictionary_steps(entries))


def test_observable_dictionary_commits_first() -> None:
    """R15.2: the local, key-view and hub observers read the committed entries."""
    hub: MessageHub[Any] = MessageHub()
    entries: ObservableDictionary[str, int, str] = ObservableDictionary(hub)
    commits_first(
        lambda: (entries.count, list(entries.items()), list(entries.keys1), list(entries.keys2)),
        [
            entries.on_item_added,
            entries.on_item_removed,
            entries.on_item_replaced,
            entries.on_reset,
            entries.keys1.on_collection_changed,
            entries.keys2.on_collection_changed,
            hub.messages,
        ],
        *_dictionary_steps(entries),
    )


def test_observable_dictionary_commits_the_entries_before_a_key_view_notifies() -> None:
    """R15.2: a key-view observer reads a computed over the entries alone fresh."""
    entries: ObservableDictionary[str, int, str] = ObservableDictionary()
    commits_first(
        lambda: entries.count,
        [entries.keys2.on_collection_changed],
        lambda: entries.add("a", 1, "one"),
        lambda: entries.remove("a", 1),
        lambda: entries.add("a", 1, "one"),
        entries.clear,
    )


def test_observable_dictionary_one_add_announces_a_dependent_once() -> None:
    """R15.2: an add with new keys changes count, keys1 and keys2 in one write."""
    entries: ObservableDictionary[str, int, str] = ObservableDictionary()
    hub = MessageHub()
    reader = probe(hub, lambda: (entries.count, list(entries.keys1), list(entries.keys2)))
    log = messages(hub, "probe")
    evaluations = reader.evaluations
    entries.add("a", 1, "one")
    assert log == ["probe.value"]
    assert reader.value == (1, ["a"], [1])
    assert reader.evaluations == evaluations + 1


def test_observable_dictionary_an_iterator_is_recorded_when_it_is_made() -> None:
    """R15.1: a computed that returns the iterator is evaluated again after a change."""
    entries: ObservableDictionary[str, int, str] = ObservableDictionary()
    reader = probe(MessageHub(), entries.items)
    entries.add("a", 1, "one")
    assert list(reader.value) == [("a", 1, "one")]


def test_observable_dictionary_a_subclass_that_edits_the_storage_is_followed() -> None:
    """R15.2: each publication helper commits the entries."""

    class Editable(ObservableDictionary[str, int, str]):
        def overwrite(self, value: str) -> None:
            for key in self._data:
                self._data[key] = value
            self._on_reset()

    entries = Editable()
    entries.add("a", 1, "one")
    commits_first(
        lambda: list(entries.items()), [entries.on_reset], lambda: entries.overwrite("two")
    )


# ── The filtered compositions ────────────────────────────────────────────────


def _view_steps(
    source: CompositeVM[ComponentVM],
    rows: dict[str, ComponentVM],
    view: FilteredCompositeVM[ComponentVM],
) -> list[Step]:
    extra = ComponentVM(name="extra", **services(MessageHub()))
    return [
        view.move_to_next_visible,
        lambda: view.set_predicate(lambda row: row.name != "b"),
        lambda: view.set_key(lambda row: row.name, reverse=True),
        view.move_to_previous_visible,
        view.move_to_last_visible,
        view.move_to_first_visible,
        _assign(view, "current", rows["a"]),
        lambda: view.set_current(None),
        lambda: source.add(extra),
        view.refresh,
    ]


def test_filtered_composite_vm_tracks() -> None:
    """R15.1: visible, visible_count, iteration and current."""
    source, rows = make_rows("a", "b", "c")
    view = FilteredCompositeVM(source)
    tracks(lambda: view_state(view), *_view_steps(source, rows, view))
    for query in (attrgetter("visible"), attrgetter("visible_count"), attrgetter("current"), list):
        source, rows = make_rows("a", "b", "c")
        view = FilteredCompositeVM(source)
        tracks(partial(query, view), *_view_steps(source, rows, view))


def test_filtered_composite_vm_commits_first() -> None:
    """R15.2: the reset and the changed observers read the committed projection and current."""
    source, rows = make_rows("a", "b", "c")
    view = FilteredCompositeVM(source)
    commits_first(
        lambda: view_state(view),
        [view.on_collection_changed, view.on_changed],
        *_view_steps(source, rows, view),
    )


def test_filtered_composite_vm_a_failed_construction_in_an_evaluation_detaches() -> None:
    """#1324: the constructor detaches from its source also where dispose() is refused (R5.7)."""
    source, _ = make_rows("a")
    calls: list[str] = []

    def fail(row: ComponentVM) -> bool:
        calls.append(row.name)
        raise ValueError("predicate")

    reader = probe(MessageHub(), lambda: FilteredCompositeVM(source, predicate=fail))
    with pytest.raises(ValueError, match="predicate"):
        _ = reader.value
    calls.clear()
    source.add(ComponentVM(name="b", **services(MessageHub())))
    assert calls == []


def test_scored_filtered_composite_vm_tracks() -> None:
    """R15.1: refresh_scores() commits the projection."""
    source, _ = make_rows("a", "b")
    scores: dict[str, int | None] = {"a": 1, "b": 2}
    view = ScoredFilteredCompositeVM(source, scorer=lambda row: scores[row.name])

    def rescore() -> None:
        scores["b"] = None
        view.refresh_scores()

    tracks(lambda: view_state(view), rescore, view.refresh_scores)


def test_scored_filtered_composite_vm_commits_first() -> None:
    """R15.2: a changed observer reads the new ranking."""
    source, _ = make_rows("a", "b")
    scores = {"a": 1, "b": 2}
    view = ScoredFilteredCompositeVM(source, scorer=lambda row: scores[row.name])

    def rescore() -> None:
        scores["a"] = 3
        view.refresh_scores()

    commits_first(lambda: view_state(view), [view.on_changed], rescore)


# ── TreeSelection ────────────────────────────────────────────────────────────


def test_tree_selection_tracks() -> None:
    """R15.1: current, also when a node leaves the tree."""
    root, child, selection = make_tree()
    tracks(
        lambda: selection.current,
        lambda: selection.select(child),
        lambda: selection.select(child),
        lambda: selection.select(root),
        selection.clear,
        lambda: selection.select(child),
        child.dispose,
    )


def test_tree_selection_a_failing_release_leaves_no_dependent_stale() -> None:
    """R15.2: clear() commits where it stores, before it releases the watch."""

    class Raising(DisposableBase):
        def dispose(self) -> None:
            raise ValueError("release")

    _root, child, selection = make_tree()
    selection.select(child)
    hub, _watch = next(iter(selection._subscriptions.values()))
    selection._subscriptions[id(hub)] = (hub, Raising())
    reader = probe(MessageHub(), lambda: selection.current)
    with pytest.raises(ValueError, match="release"):
        selection.clear()
    assert reader.value is selection.current is None


def test_tree_selection_commits_first() -> None:
    """R15.2: a current_changed observer reads the new node."""
    root, child, selection = make_tree()
    commits_first(
        lambda: selection.current,
        [selection.current_changed],
        lambda: selection.select(child),
        lambda: selection.select(root),
        selection.clear,
        lambda: selection.select(child),
        child.dispose,
    )


# ── ModalVM ──────────────────────────────────────────────────────────────────


@pytest.mark.parametrize("result", ["ok", "cancelled"])
def test_modal_vm_tracks_and_commits_first(result: str) -> None:
    """R15.1, R15.2: is_dismissed and result, by dismiss() and by dispose()."""
    for commits in (False, True):
        modal: ModalVM[str] = ModalVM("cancelled")
        dismiss = partial(modal.dismiss, "ok") if result == "ok" else modal.dispose
        read = partial(lambda modal: (modal.is_dismissed, modal.result), modal)
        if commits:
            commits_first(read, [modal.dismissed], dismiss)
        else:
            tracks(read, dismiss)
        assert read() == (True, result)


def test_modal_vm_a_second_dismissal_changes_nothing() -> None:
    """R15.1: the dismissal drops the node, so a later read records nothing."""
    modal: ModalVM[str] = ModalVM("cancelled")
    hub = MessageHub()
    reader = probe(hub, lambda: modal.result)
    log = messages(hub, "probe")
    modal.dismiss("ok")
    modal.dismiss("late")
    modal.dispose()
    assert log == ["probe.value"]
    assert reader.value == "ok"
    frame = RecordingFrame()
    run_frame(frame, lambda: modal.is_dismissed, evaluation=True)
    assert frame.sources == []


# ── NotificationVM and ConfirmationVM ────────────────────────────────────────


def test_notification_vm_tracks() -> None:
    """R15.1: remaining_time and opacity at each announced tick, and is_resolved."""
    hub, scheduler, notification = make_notification()
    vm = NotificationVM(
        notification, hub, scheduler, timedelta(seconds=10), tick_interval=timedelta(seconds=2)
    )
    tracks(
        lambda: (vm.remaining_time, vm.opacity, vm.is_resolved),
        lambda: scheduler.advance_to(2.0),
        lambda: scheduler.advance_to(4.0),
        vm.dismiss_command.execute,
    )
    assert vm.is_resolved
    assert vm.opacity == pytest.approx(0.6)


def test_notification_vm_commits_first() -> None:
    """R15.2: the hub and every property observer run after the commit of the resolution."""
    hub, scheduler, notification = make_notification()
    vm = NotificationVM(notification, hub, scheduler, timedelta(seconds=10))
    commits_first(
        lambda: vm.is_resolved, [vm.property_changed, hub.pending], vm.dismiss_command.execute
    )


def test_notification_vm_follows_an_external_resolution_and_the_expiry() -> None:
    """R15.2: the hub, notify_external_resolve() and the timer commit the resolution."""
    for resolve in ("hub", "call", "timer"):
        hub, scheduler, notification = make_notification()
        vm = NotificationVM(notification, hub, scheduler, timedelta(seconds=10))
        reader = probe(MessageHub(), lambda vm=vm: vm.is_resolved)  # type: ignore[misc]
        if resolve == "hub":
            hub.resolve(notification, NotificationReaction.REJECT)
        elif resolve == "call":
            vm.notify_external_resolve()
        else:
            scheduler.advance_to(10.0)
        assert reader.value is vm.is_resolved is True, resolve


def test_confirmation_vm_tracks() -> None:
    """R15.1: both commands of a confirmation commit is_resolved."""
    for name in ("approve_command", "reject_command"):
        hub, scheduler, notification = make_notification()
        vm = ConfirmationVM(notification, hub, scheduler)
        tracks(lambda vm=vm: vm.is_resolved, getattr(vm, name).execute)  # type: ignore[misc]
        assert vm.is_resolved


def test_confirmation_vm_commits_first() -> None:
    """R15.2: an observer reads the committed resolution."""
    hub, scheduler, notification = make_notification()
    vm = ConfirmationVM(notification, hub, scheduler)
    commits_first(lambda: vm.is_resolved, [vm.property_changed], vm.reject_command.execute)


# ── AsyncRelayCommand ────────────────────────────────────────────────────────


async def test_async_relay_command_tracks() -> None:
    """R10.5, R15.1: is_executing at the start and at the end of a run, on both paths."""
    hub = MessageHub()
    gate = asyncio.Event()

    async def work() -> None:
        await gate.wait()

    command = AsyncRelayCommand.builder().task(work).build()
    reader = probe(hub, lambda: command.is_executing)
    log = messages(hub, "probe")
    for start in ("execute_async", "execute"):
        log.clear()
        gate.clear()
        running = None
        if start == "execute":
            command.execute()
        else:
            running = asyncio.ensure_future(command.execute_async())
            await asyncio.sleep(0)
        assert log == ["probe.value"]
        assert reader.value is True
        gate.set()
        for _ in range(5):
            await asyncio.sleep(0)
        assert running is None or running.done()
        assert log == ["probe.value", "probe.value"]
        assert reader.value is False


async def test_async_relay_command_commits_first() -> None:
    """R15.2: the listeners of both raises read the committed flag."""
    command = AsyncRelayCommand.builder().task(lambda: asyncio.sleep(0)).build()
    reader = probe(MessageHub(), lambda: command.is_executing)
    seen: list[tuple[bool, bool]] = []
    command.can_execute_changed.subscribe(
        lambda _value: seen.append((reader.value, command.is_executing))
    )
    await command.execute_async()
    assert seen == [(True, True), (False, False)]


async def test_async_relay_command_disposed_while_it_runs_announces_the_end() -> None:
    """R15.1: the node outlives the disposal until the run ends, then it is dropped."""
    hub = MessageHub()
    gate = asyncio.Event()

    async def work() -> None:
        await gate.wait()

    command = AsyncRelayCommand.builder().task(work).build()
    reader = probe(hub, lambda: command.is_executing)
    running = asyncio.ensure_future(command.execute_async())
    await asyncio.sleep(0)
    assert reader.value is True
    log = messages(hub, "probe")
    command.dispose()
    assert reader.value is True
    await asyncio.gather(running, return_exceptions=True)
    assert log == ["probe.value"]
    assert reader.value is command.is_executing is False
    assert command._native_nodes == {}
    frame = RecordingFrame()
    run_frame(frame, lambda: command.is_executing, evaluation=True)
    assert frame.sources == []


def test_async_relay_command_an_unstarted_run_announces_its_release() -> None:
    """R15.2: an interrupted start commits the flag again."""
    command = AsyncRelayCommand.builder().task(lambda: asyncio.sleep(0)).build()
    reader = probe(MessageHub(), lambda: command.is_executing)

    def interrupt(_value: object) -> None:
        if command.is_executing:
            assert reader.value is True
            raise KeyboardInterrupt

    command.can_execute_changed.subscribe(interrupt)
    with pytest.raises(KeyboardInterrupt):
        command.execute()
    assert reader.value is command.is_executing is False


async def test_async_relay_command_a_task_cancelled_before_its_start_announces_the_end() -> None:
    """R15.2: the release of a run that never started commits the flag."""
    command = AsyncRelayCommand.builder().task(lambda: asyncio.sleep(0)).build()
    reader = probe(MessageHub(), lambda: command.is_executing)
    before = asyncio.all_tasks()
    command.execute()
    assert reader.value is True
    for task in asyncio.all_tasks() - before:
        task.cancel()
    for _ in range(3):
        await asyncio.sleep(0)
    assert reader.value is command.is_executing is False


# ── The route of a drain failure (R16.10) ────────────────────────────────────
# Each case returns a read, and an act of a source, a timer or a task that changes it.

Act = Callable[[], object]


def _pager_source() -> tuple[Callable[[], Any], Act]:
    changed: Subject[object] = Subject()

    class Source(list[int]):
        on_collection_changed = changed

    values = Source([1])
    pager: PagedComposition[int] = PagedComposition(values, 1)

    def act() -> None:
        values.append(2)
        changed.on_next(None)

    return lambda: pager.page_count, act


def _filter_source() -> tuple[Callable[[], Any], Act]:
    source, _ = make_rows("a", "b")
    allowed = ["a"]
    view = FilteredCompositeVM(source, predicate=lambda row: row.name in allowed)

    def act() -> None:
        allowed.append("b")
        source._collection_changed_subject.on_next(CollectionChangedEvent(action="reset"))

    return lambda: view.visible_count, act


def _tree_message() -> tuple[Callable[[], Any], Act]:
    _root, child, selection = make_tree()
    selection.select(child)

    def act() -> None:
        child._hierarchical_parent = None
        child.hub.send(PropertyChangedMessage.create(child, child.name, "parent"))

    return lambda: selection.current, act


def _hub_resolution() -> tuple[Callable[[], Any], Act]:
    hub, scheduler, notification = make_notification()
    vm = NotificationVM(notification, hub, scheduler)
    return lambda: vm.is_resolved, lambda: hub.resolve(notification, NotificationReaction.REJECT)


def _decay_tick() -> tuple[Callable[[], Any], Act]:
    hub, scheduler, notification = make_notification()
    vm = NotificationVM(
        notification, hub, scheduler, timedelta(seconds=10), tick_interval=timedelta(seconds=1)
    )
    return lambda: vm.remaining_time, lambda: scheduler.advance_to(1.0)


def _async_command() -> tuple[Callable[[], Any], Act]:
    command = AsyncRelayCommand.builder().task(lambda: asyncio.sleep(0)).build()
    executing: list[bool] = []
    command.can_execute_changed.subscribe(lambda _value: executing.append(command.is_executing))
    return lambda: (len(executing), command.is_executing), command.execute_async


def _approval() -> tuple[Callable[[], Any], Act]:
    form = make_form()
    form.set_model(2)
    return lambda: (form.is_approving, form.snapshot), form.approve_async


def _failed_approval() -> tuple[Callable[[], Any], Act]:
    async def persist(_model: int) -> None:
        raise LookupError("persister")

    form = make_form(persister=persist)

    async def act() -> None:
        with pytest.raises(LookupError, match="persister"):
            await form.approve_async()

    return lambda: form.is_approving, act


@pytest.mark.parametrize(
    "build",
    [
        _pager_source,
        _filter_source,
        _tree_message,
        _hub_resolution,
        _decay_tick,
        _async_command,
        _approval,
        _failed_approval,
    ],
    ids=lambda build: build.__name__.strip("_"),
)
async def test_an_observer_failure_does_not_reach_a_source_a_timer_or_a_task(
    build: Callable[[], tuple[Callable[[], Any], Act]], caplog: pytest.LogCaptureFixture
) -> None:
    """R16.10: only a direct caller gets the failure of a drain."""
    read, act = build()
    reader = probe(MessageHub(), read)

    def fail(_name: str) -> None:
        raise ValueError("observer")

    reader._property_changed_subject.subscribe(fail)
    before = read()
    with caplog.at_level(logging.ERROR, logger="vmx._reactive.graph"):
        result = act()
        if inspect.isawaitable(result):
            await result
        assert inspect.isawaitable(result) or read() != before
    assert reader.value == read()
    routes = {
        (type(record.exc_info[1]), getattr(record, "vmx_channel", None))
        for record in caplog.records
        if record.exc_info
    }
    assert routes == {(ValueError, "ReactiveGraph")}


async def test_searchable_state_an_observer_failure_does_not_reach_the_source(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.10: the recompute holds the drain, and the source causes it."""
    source: Subject[object] = Subject()
    search = make_searchable(source_changes=source)
    mirror = Mirror(MessageHub())
    snapshots: list[int] = []

    def follow(_items: list[str]) -> None:
        snapshots.append(1)
        mirror.set(copy=len(snapshots))

    def fail(_name: str) -> None:
        raise ValueError("observer")

    search.filtered.subscribe(follow)
    mirror._property_changed_subject.subscribe(fail)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive.graph"):
        source.on_next(None)
    assert mirror.copy == 2
    assert [getattr(record, "vmx_channel", None) for record in caplog.records] == ["ReactiveGraph"]


# ── The publication hold and one write per mutation (R15.2) ──────────────────


def test_a_write_by_an_observer_is_announced_after_the_objects_own_notifications() -> None:
    """R15.2: a publication holds the drain."""
    hub = MessageHub()
    items: ObservableList[int] = ObservableList()
    mirror = Mirror(hub)
    log: list[str] = []
    mirror._property_changed_subject.subscribe(log.append)
    items.on_item_added.subscribe(lambda _value: mirror.set(copy=items.count))
    items.on_property_changed.subscribe(log.append)
    items.append(1)
    assert log == ["Count", "copy"]


def _note(hub: MessageHub, name: str) -> None:
    hub.send(PropertyChangedMessage.create(None, "own", name))


def _deny_case(hub: MessageHub) -> tuple[Callable[[], Any], Step]:
    form = make_form(hub)
    form.set_model(2)
    return lambda: form.model, form.deny_command.execute


def _dismiss_case(hub: MessageHub) -> tuple[Callable[[], Any], Step]:
    notifications, scheduler, notification = make_notification()
    vm = NotificationVM(notification, notifications, scheduler)
    vm.property_changed.subscribe(partial(_note, hub))
    return lambda: vm.is_resolved, vm.dismiss_command.execute


def _reject_case(hub: MessageHub) -> tuple[Callable[[], Any], Step]:
    notifications, scheduler, notification = make_notification()
    vm = ConfirmationVM(notification, notifications, scheduler)
    vm.property_changed.subscribe(partial(_note, hub))
    return lambda: vm.is_resolved, vm.reject_command.execute


def _mark_case(hub: MessageHub) -> tuple[Callable[[], Any], Step]:
    changes: ChangeSet[int] = ChangeSet()
    changes.pending.subscribe(lambda _value: _note(hub, "pending"))
    return lambda: changes.count, lambda: changes.mark_added(1)


@pytest.mark.parametrize(
    "build",
    [_deny_case, _dismiss_case, _reject_case, _mark_case],
    ids=lambda build: build.__name__.strip("_"),
)
def test_a_dependent_is_announced_once_after_the_objects_own_notifications(
    build: Callable[[MessageHub], tuple[Callable[[], Any], Step]],
) -> None:
    """R15.2: a mutation is one write, which settles when it returns."""
    hub = MessageHub()
    read, act = build(hub)
    probe(hub, read)
    log = messages(hub, "own", "FormVM", "probe")
    act()
    assert len(log) > 1
    assert log[-1] == "probe.value"
    assert "probe.value" not in log[:-1]


def test_a_mutation_inside_a_change_scope_settles_with_the_scope() -> None:
    """R7.1: the scope settles, once."""
    hub = MessageHub()
    items: ObservableList[int] = ObservableList()
    expansion = ExpandableState()
    reader = probe(hub, lambda: (items.count, expansion.is_expanded))
    log = messages(hub, "probe")
    with change():
        items.append(1)
        expansion.expand()
        assert reader.value == (1, True)
        assert log == []
    assert log == ["probe.value"]


def test_a_direct_call_raises_the_failure_of_an_observer_of_a_dependent() -> None:
    """R16.10: the caller of a mutation gets it, as the caller of a hand-written setter does."""
    items: ObservableList[int] = ObservableList()
    reader = probe(MessageHub(), lambda: items.count)

    def fail(_name: str) -> None:
        raise ValueError("observer")

    reader._property_changed_subject.subscribe(fail)
    with pytest.raises(ValueError, match="observer"):
        items.append(1)
    assert items.count == 1
