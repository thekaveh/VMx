"""Writes and settles (R3.9, R6.1 to R6.9, R7.6, R8.1, R8.3, R10.3): acceptance, commit, eager
nodes, the equality cut-off, the changed set, the schedule, heights and the diamond."""

from __future__ import annotations

import operator
from typing import Any

import pytest

from tests.unit.reactive.support import (
    Derived,
    GateOwner,
    GraphVM,
    StubCommand,
    StubEffect,
    activate_for_test,
    computed_node,
    hub_names,
    memo_node,
    peek,
    read,
    record_deliveries,
    state_node,
    write,
)
from vmx._reactive.development import set_development_diagnostics
from vmx._reactive.graph import (
    ReactiveNode,
    bump_versions,
    change,
    is_memoized,
    read_source,
    write_sources,
)
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub


def _diamond(vm: GraphVM, seen: list[str]) -> tuple[ReactiveNode, Derived, Derived, Derived]:
    """A -> B, A -> C, B + C -> D (R6.9). D records the B and C that it reads."""
    a = state_node(vm, "a", 1)
    b = computed_node(vm, "b", lambda: read(a) + 1)
    c = computed_node(vm, "c", lambda: read(a) * 10)

    def d_value() -> str:
        pair = f"{read(b.node)}:{read(c.node)}"
        seen.append(pair)
        return pair

    d = computed_node(vm, "d", d_value)
    activate_for_test(vm)
    return a, b, c, d


def test_r8_3_each_changed_value_is_one_helper_call_hub_message_first() -> None:
    """R8.1, R8.3: one hub message, then one local name, per changed value, by height then index."""
    vm = GraphVM("diamond")
    a, *_ = _diamond(vm, [])
    events = record_deliveries(vm)

    write(a, 2)

    assert events == [
        "hub:diamond.a",
        "local:diamond.a",
        "hub:diamond.b",
        "local:diamond.b",
        "hub:diamond.c",
        "local:diamond.c",
        "hub:diamond.d",
        "local:diamond.d",
    ]


def test_r6_4_an_equal_recomputation_keeps_its_version_and_skips_its_dependents() -> None:
    """R6.4, R6.5: an equal value is no change; its dependents become clean without evaluation."""
    vm = GraphVM("parity")
    n = state_node(vm, "n", 1)
    odd = computed_node(vm, "odd", lambda: read(n) % 2 == 1)
    text_runs: list[bool] = []

    def text_value() -> str:
        text_runs.append(True)
        return "odd" if read(odd.node) else "even"

    text = computed_node(vm, "text", text_value)
    activate_for_test(vm)
    names = hub_names(vm.message_hub)
    odd_version = odd.node.version
    text_runs.clear()

    write(n, 3)
    assert names == ["parity.n"]
    assert odd.node.version == odd_version
    assert text_runs == []
    assert is_memoized(text.node)

    write(n, 4)
    assert names == ["parity.n", "parity.n", "parity.odd", "parity.text"]
    assert peek(text.node) == "even"


def test_r6_9_one_write_evaluates_each_diamond_node_once_and_announces_d_once() -> None:
    """R6.9: B, C and D are evaluated at most once each; D sees a consistent B and C."""
    set_development_diagnostics(False)
    vm = GraphVM("diamond")
    seen: list[str] = []
    a, b, c, d = _diamond(vm, seen)
    names = hub_names(vm.message_hub)
    versions = (b.node.version, c.node.version, d.node.version)
    seen.clear()

    write(a, 5)

    assert seen == ["6:50"]
    assert (b.node.version, c.node.version, d.node.version) == tuple(v + 1 for v in versions)
    assert names.count("diamond.d") == 1


def test_r6_9_two_writes_are_two_settles_and_announce_d_twice() -> None:
    """R6.9, R7.6: two writes announce D twice when D changed twice; nothing is merged."""
    vm = GraphVM("twice")
    a, *_ = _diamond(vm, [])
    names = hub_names(vm.message_hub)

    write(a, 2)
    write(a, 3)

    assert names.count("twice.d") == 2


def test_r9_4_a_name_changed_by_an_outer_and_a_nested_settle_is_announced_by_both() -> None:
    """R9.4: both settles announce D; observers read the state current at delivery."""
    vm = GraphVM("lossless")
    a, _b, _c, d = _diamond(vm, [])
    values: list[str] = []

    def on_message(message: object) -> None:
        if not isinstance(message, PropertyChangedMessage) or message.sender is not vm:
            return
        if message.property_name == "a" and peek(a) == 2:
            write(a, 3)
        if message.property_name == "d":
            values.append(peek(d.node))

    vm.message_hub.messages.subscribe(on_message)
    write(a, 2)

    assert values == ["4:30", "4:30"]


def test_r8_1_one_settle_announces_by_height_and_index_then_raises_then_runs() -> None:
    """R8.1, R6.6: announcements by height then index, then command raises, then reaction runs."""
    vm = GraphVM("ordered")
    x = state_node(vm, "x", 1)
    y = state_node(vm, "y", 1)
    top_holder: list[Derived] = []
    # Created before `low`, so creation order differs from height order.
    top = computed_node(vm, "top", lambda: read(top_holder[0].node) + 1)
    low = computed_node(vm, "low", lambda: read(x) + read(y))
    top_holder.append(low)
    activate_for_test(vm)
    events: list[str] = []

    def on_message(message: object) -> None:
        if isinstance(message, PropertyChangedMessage):
            events.append(f"hub:{message.property_name}")

    vm.message_hub.messages.subscribe(on_message)
    effect = StubEffect(vm.owner, lambda: events.append(f"reaction:{read(top.node)}"))
    effect.start()
    command = StubCommand(vm.owner, lambda: read(x) > 0, lambda: events.append("raise"))
    command.can_execute()
    events.clear()

    write_sources([(y, 2), (x, 3)])

    assert events == ["hub:x", "hub:y", "hub:low", "hub:top", "raise", "reaction:6"]


def test_r6_1_bumping_an_invalidation_node_announces_only_a_change() -> None:
    """R6.1: invalidate re-evaluates a computed over an outside input, announcing only a change."""
    vm = GraphVM("bookmark")
    store: set[str] = set()
    marked = computed_node(vm, "marked", lambda: "a" in store)
    activate_for_test(vm)
    names = hub_names(vm.message_hub)

    bump_versions([marked.invalidation])
    assert names == []

    store.add("a")
    bump_versions([marked.invalidation])
    assert names == ["bookmark.marked"]
    assert peek(marked.node) is True


def test_r6_1_bumping_a_memo_invalidation_evaluates_the_memo_and_its_dependents() -> None:
    """R6.1, R3.11: memo.invalidate makes the memo dirty; a computed that reads it is announced."""
    vm = GraphVM("bookmark")
    store: set[str] = set()
    upper = memo_node(vm, lambda _previous: ",".join(sorted(store)).upper())
    computed_node(vm, "memo_text", lambda: read(upper.node))
    activate_for_test(vm)
    names = hub_names(vm.message_hub)

    store.add("b")
    bump_versions([upper.invalidation])

    assert names == ["bookmark.memo_text"]
    assert peek(upper.node) == "B"


def test_r6_1_a_bump_reaches_the_readers_of_a_plain_getter_of_a_view_model_not_activated() -> None:
    """R6.1, R3.10: a plain getter reads the invalidation node in its reader's frame."""
    hub = MessageHub()
    bookmark = GraphVM("bookmark", hub)
    reader = GraphVM("reader", hub)
    store: set[str] = set()
    marked = computed_node(bookmark, "marked", lambda: "a" in store)

    def plain_marked() -> bool:
        read_source(marked.invalidation)
        return "a" in store

    computed_node(reader, "text", lambda: "marked" if plain_marked() else "free")
    activate_for_test(reader)
    names = hub_names(hub)

    store.add("a")
    bump_versions([marked.invalidation])

    assert names == ["reader.text"]


def test_r10_3_after_one_raise_a_command_frame_has_no_sources_until_evaluated_again() -> None:
    """R6.6 b, R10.3: a raise clears the command's dependency set."""
    vm = GraphVM("command")
    x = state_node(vm, "x", 1)
    raises: list[bool] = []
    command = StubCommand(vm.owner, lambda: read(x) > 0, lambda: raises.append(True))

    assert command.can_execute()
    assert command.sources == [x]

    write(x, 2)
    assert raises == [True]
    assert command.sources == []
    assert x.observers == {}

    write(x, 3)
    assert raises == [True]

    assert command.can_execute()
    write(x, 4)
    assert raises == [True, True]


def test_r6_2_a_write_that_changes_nothing_is_not_accepted() -> None:
    """R6.2: an equal value queues and announces nothing."""
    vm = GraphVM("accept")
    s = state_node(vm, "s", 1)
    names = hub_names(vm.message_hub)
    version = s.version

    assert write(s, 1) is False
    assert names == []
    assert s.version == version
    assert write(s, 2) is True
    assert names == ["accept.s"]


def test_r6_2_a_write_to_an_owner_that_published_disposed_is_ignored() -> None:
    """R6.2: no error, no change; an invalidation of a disposed owner is ignored too."""
    owner = GateOwner("Gone(x)")
    s = ReactiveNode("state", owner, "s", 1)
    invalidation = ReactiveNode("invalidation", owner, "c:invalidate", 0)
    owner.disposing = True

    assert write(s, 2) is False
    bump_versions([invalidation])

    assert (s.value, s.version) == (1, 0)
    assert (invalidation.value, invalidation.version) == (0, 0)


def test_r6_3_an_accepted_write_adds_one_to_the_version_and_brings_dependents_up_to_date() -> None:
    """R6.3, R6.4: one more version; direct and transitive dependents are brought up to date."""
    vm = GraphVM("commit")
    s = state_node(vm, "s", 1)
    a = computed_node(vm, "a", lambda: read(s))
    b = computed_node(vm, "b", lambda: read(a.node))
    activate_for_test(vm)
    s_version = s.version
    b_version = b.node.version

    write(s, 2)

    assert s.version == s_version + 1
    assert (a.node.value, b.node.value) == (2, 2)
    assert b.node.version == b_version + 1


def test_r6_4_an_eager_computed_is_evaluated_once_and_an_unread_memo_stays_dirty() -> None:
    """R6.4, R3.11: a published computed is eager; a memo that no eager node reads waits."""
    vm = GraphVM("eager")
    s = state_node(vm, "s", 1)
    runs = {"published": 0, "memo": 0}

    def published() -> Any:
        runs["published"] += 1
        return read(s)

    def memo(_previous: Any) -> Any:
        runs["memo"] += 1
        return read(s)

    computed_node(vm, "published", published)
    lazy = memo_node(vm, memo)
    activate_for_test(vm)
    runs["published"] = 0

    write(s, 2)
    assert runs == {"published": 1, "memo": 0}
    assert read(lazy.node) == 2
    assert runs == {"published": 1, "memo": 1}

    write(s, 3)
    assert runs == {"published": 2, "memo": 1}
    assert read(lazy.node) == 3
    assert runs == {"published": 2, "memo": 2}


def test_r6_1_one_invalidation_of_several_computeds_is_one_write() -> None:
    """R6.1, R6.4: one bump of several invalidation nodes settles once, by height then index."""
    vm = GraphVM("invalidate")
    outside = {"value": 1}
    evaluations: list[str] = []

    def value(name: str) -> Any:
        evaluations.append(name)
        return outside["value"]

    first = computed_node(vm, "first", lambda: value("first"))
    second = computed_node(vm, "second", lambda: value("second"))
    activate_for_test(vm)
    names = hub_names(vm.message_hub)
    evaluations.clear()

    outside["value"] = 2
    bump_versions([second.invalidation, first.invalidation])

    assert evaluations == ["first", "second"]
    assert names == ["invalidate.first", "invalidate.second"]


def test_r6_1_an_invalidation_that_fails_midway_settles_what_it_committed() -> None:
    """R6.1, R7.3: the bumps before the error settle and are announced; then the error is raised."""
    vm = GraphVM("midway")
    first = computed_node(vm, "first", lambda: len(store))
    store: list[int] = []
    activate_for_test(vm)
    names = hub_names(vm.message_hub)

    def invalidations() -> Any:
        store.append(1)
        yield first.invalidation
        raise ValueError("iterator failed")

    with pytest.raises(ValueError, match="iterator failed"):
        bump_versions(invalidations())

    assert names == ["midway.first"]
    assert peek(first.node) == 1


def test_r6_5_a_baseline_inside_a_change_scope_is_no_change() -> None:
    """R6.5, R4.1: a computed baselined inside a scope takes its current value as settled."""
    vm = GraphVM("late")
    s = state_node(vm, "s", 1)
    late = computed_node(vm, "late", lambda: read(s) * 2)
    names = hub_names(vm.message_hub)

    with change():
        write(s, 2)
        activate_for_test(vm)

    assert names == ["late.s"]
    assert peek(late.node) == 4


def _parity_memo(vm: GraphVM, s: ReactiveNode, runs: list[int]) -> Derived:
    def parity(_previous: Any) -> Any:
        runs.append(read(s))
        return read(s) % 2

    return memo_node(vm, parity)


def test_r6_4_a_memo_that_a_command_reads_is_eager_while_the_command_reads_it() -> None:
    """R6.4 ii, R6.6 b: the settle evaluates the memo; an equal value raises nothing."""
    vm = GraphVM("eager-command")
    s = state_node(vm, "s", 1)
    runs: list[int] = []
    parity = _parity_memo(vm, s, runs)
    raises: list[bool] = []
    command = StubCommand(vm.owner, lambda: read(parity.node) == 1, lambda: raises.append(True))
    command.can_execute()
    runs.clear()

    write(s, 3)
    assert (runs, raises) == ([3], [])

    write(s, 4)
    assert (runs, raises) == ([3, 4], [True])
    assert parity.node.frame_observers == 0

    # The raise cleared the command's dependency set: the memo is no longer eager.
    write(s, 5)
    assert runs == [3, 4]


def test_r6_4_a_memo_that_a_reaction_reads_is_eager() -> None:
    """R6.4 iii, R6.6 c: the settle evaluates the memo; an equal value queues no run."""
    vm = GraphVM("eager-reaction")
    s = state_node(vm, "s", 1)
    runs: list[int] = []
    parity = _parity_memo(vm, s, runs)
    effect_runs: list[Any] = []
    effect = StubEffect(vm.owner, lambda: effect_runs.append(read(parity.node)))
    effect.start()
    runs.clear()

    write(s, 3)
    assert (runs, effect_runs) == ([3], [1])

    write(s, 4)
    assert (runs, effect_runs) == ([3, 4], [1, 0])
    assert parity.node.frame_observers == 1


def test_r3_9_a_failed_node_is_evaluated_again_at_most_once_per_settle() -> None:
    """R3.9, R16.1: two readers in one settle reuse the failure; a direct read re-evaluates."""
    vm = GraphVM("once")
    s = state_node(vm, "s", 1)
    calls: list[int] = []

    def failing() -> Any:
        calls.append(read(s))
        if read(s) < 0:
            raise ValueError("negative")
        return read(s)

    source = computed_node(vm, "failing", failing)

    def reader() -> Any:
        try:
            return read(source.node)
        except ValueError:
            return "fault"

    first = computed_node(vm, "first", reader)
    second = computed_node(vm, "second", reader)
    activate_for_test(vm)
    calls.clear()

    write(s, -1)
    assert calls == [-1]
    assert (peek(first.node), peek(second.node)) == ("fault", "fault")

    calls.clear()
    with pytest.raises(ValueError, match="negative"):
        peek(source.node)
    with pytest.raises(ValueError, match="negative"):
        peek(source.node)
    assert calls == [-1, -1]


def test_r6_5_a_change_from_a_value_to_an_error_and_back_is_announced() -> None:
    """R6.5, R16.1: entering and leaving the error state are changes."""
    vm = GraphVM("changed")
    s = state_node(vm, "s", 1)

    def value() -> Any:
        if read(s) == 2:
            raise ValueError("two")
        return read(s)

    computed_node(vm, "c", value)
    activate_for_test(vm)
    names = hub_names(vm.message_hub)

    write(s, 2)
    assert names == ["changed.s", "changed.c"]
    write(s, 3)
    assert names == ["changed.s", "changed.c", "changed.s", "changed.c"]


def test_r6_6_a_settle_delivers_its_announcements_before_the_runs_it_causes() -> None:
    """R6.6, R6.7: announcements first; a write delivers its entries before it returns."""
    vm = GraphVM("schedule")
    s = state_node(vm, "s", 1)
    events: list[str] = []
    vm.message_hub.messages.subscribe(lambda _message: events.append("announce"))

    def run() -> None:
        read(s)
        events.append("run")

    effect = StubEffect(vm.owner, run)
    effect.start()
    events.clear()

    write(s, 2)

    assert events == ["announce", "run"]


def test_r6_8_a_source_has_height_0_and_a_computed_one_more_than_its_deepest_dependency() -> None:
    """R6.8: heights follow the current dependencies."""
    vm = GraphVM("height")
    s = state_node(vm, "s", 1)
    a = computed_node(vm, "a", lambda: read(s))
    b = computed_node(vm, "b", lambda: read(a.node))
    lonely = memo_node(vm, lambda _previous: 1)
    activate_for_test(vm)

    assert (s.height, a.node.height, b.node.height) == (0, 1, 2)
    assert peek(lonely.node) == 1
    assert lonely.node.height == 1


def test_r6_4_an_equal_fresh_list_is_no_change_under_the_default_equality() -> None:
    """R6.4, R6.5, R6.10: ``==`` keeps the old instance; identity announces a fresh one."""
    vm = GraphVM("lists")
    n = state_node(vm, "n", 1)
    noise = state_node(vm, "noise", 0)

    def fresh_list() -> list[Any]:
        read(noise)
        return [read(n)]

    fresh = computed_node(vm, "fresh", fresh_list, equals=operator.is_)
    stable = computed_node(vm, "stable", fresh_list)
    activate_for_test(vm)
    first_fresh = peek(fresh.node)
    first_stable = peek(stable.node)
    assert peek(fresh.node) is first_fresh
    names = hub_names(vm.message_hub)

    write(noise, 1)

    assert names == ["lists.noise", "lists.fresh"]
    assert peek(fresh.node) is not first_fresh
    assert peek(stable.node) is first_stable


@pytest.mark.parametrize("development", [False, True])
def test_r3_9_reading_a_memoized_computed_does_not_run_its_function_again(
    development: bool,
) -> None:
    """R3.9, R19.13: a clean computed returns its memoized value, whatever the switch."""
    set_development_diagnostics(development)
    vm = GraphVM("counted")
    n = state_node(vm, "n", 1)
    calls: list[int] = []

    def twice() -> Any:
        calls.append(1)
        return read(n) * 2

    doubled = computed_node(vm, "twice", twice)
    activate_for_test(vm)
    calls.clear()

    assert [read(doubled.node) for _ in range(5)] == [2] * 5
    assert calls == []


@pytest.mark.parametrize(
    ("equals", "expected"),
    [(operator.eq, []), (operator.is_, ["box.point"])],
    ids=["eq", "identity"],
)
def test_r7_2_writes_that_cancel_out_announce_only_what_the_equality_calls_changed(
    equals: Any, expected: list[str]
) -> None:
    """R7.2: x and label are not announced; a fresh dict is announced only under identity."""
    vm = GraphVM("box")
    x = state_node(vm, "x", 0)
    computed_node(vm, "point", lambda: {"x": read(x)}, equals=equals)
    computed_node(vm, "label", lambda: f"x={read(x)}")
    activate_for_test(vm)
    names = hub_names(vm.message_hub)

    with change():
        write(x, 1)
        write(x, 0)

    assert names == expected


def test_r6_9_a_diamond_whose_list_branch_is_equal_evaluates_and_announces_the_join_once() -> None:
    """R6.9, R6.4: the equal list keeps its instance; the join is evaluated and announced once."""
    vm = GraphVM("diamond")
    n = state_node(vm, "n", 1)
    parity = computed_node(vm, "parity", lambda: ["even" if read(n) % 2 == 0 else "odd"])
    size = computed_node(vm, "size", lambda: read(n))
    joins: list[str] = []

    def joined() -> str:
        value = f"{''.join(read(parity.node))}:{read(size.node)}"
        joins.append(value)
        return value

    computed_node(vm, "joined", joined)
    activate_for_test(vm)
    first_parity = peek(parity.node)
    joins.clear()
    names = hub_names(vm.message_hub)

    write(n, 3)

    assert peek(parity.node) is first_parity
    assert joins == ["odd:3"]
    assert names == ["diamond.n", "diamond.size", "diamond.joined"]
