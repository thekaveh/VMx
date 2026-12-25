"""Tracking (R5.1 to R5.6, R18.7): edges with the read version, dynamic dependency sets, reads
of derived nodes, untracked reads and peeks, reads after disposal and per-thread frames."""

from __future__ import annotations

import threading
from typing import Any

from tests.liveness import join_thread
from tests.unit.reactive.support import (
    Derived,
    GraphVM,
    RecordingFrame,
    StubEffect,
    activate_for_test,
    computed_node,
    hub_names,
    memo_node,
    peek,
    read,
    signal_node,
    state_node,
    write,
)
from vmx._reactive.graph import (
    DerivedNode,
    as_evaluation,
    baseline,
    in_evaluation,
    is_consumer_read,
    is_tracking,
    read_derived,
    read_source,
    run_frame,
    untracked,
)
from vmx.services.message_hub import MessageHub


def test_r5_1_a_frame_records_an_edge_with_the_version_of_its_first_read() -> None:
    """R5.1, R9.2: the edge is installed at the read, and the first read decides the version."""
    vm = GraphVM("edges")
    s = state_node(vm, "s", 1)
    frame = RecordingFrame()
    first_version = s.version

    def body() -> None:
        read(s)
        write(s, 2)
        read(s)

    run_frame(frame, body, evaluation=False)

    assert frame.sources == [s]
    assert frame.source_versions == [first_version]
    assert s.version == first_version + 1
    assert frame in s.observers
    assert frame.affected_count == 1
    assert frame.changed_since_read()


def test_r5_1_r5_2_each_run_replaces_the_dependency_set_of_its_frame() -> None:
    """R5.1, R5.2: a frame records each read, and each run replaces its dependency set."""
    vm = GraphVM("frame")
    flag = state_node(vm, "flag", True)
    a = state_node(vm, "a", 1)
    b = state_node(vm, "b", 2)
    seen: list[Any] = []
    effect = StubEffect(vm.owner, lambda: seen.append(read(a) if read(flag) else read(b)))

    effect.start()
    assert effect.sources == [flag, a]
    assert effect.source_versions == [flag.version, a.version]

    write(flag, False)
    assert seen == [1, 2]
    assert effect.sources == [flag, b]
    assert a.observers == {}
    assert effect in b.observers


def _owner_and_child(hub: MessageHub) -> dict[str, Any]:
    """The prototype's owner and member: the member's computed reads a callback option (R5.3)."""
    owner = GraphVM("owner", hub)
    child = GraphVM("child", hub)
    page = signal_node(owner.owner, "page", "home")
    mode = state_node(owner, "mode", "light")
    options = {"page": lambda: read(page)}
    label = computed_node(child, "label", lambda: options["page"]().upper())
    summary = computed_node(owner, "summary", lambda: f"{read(label.node)}/{read(mode)}")
    peeked = computed_node(owner, "peeked", lambda: peek(page))
    hidden = computed_node(owner, "hidden", lambda: untracked(lambda: read(mode)))
    activate_for_test(child)
    activate_for_test(owner)
    return {
        "page": page,
        "mode": mode,
        "label": label,
        "summary": summary,
        "peeked": peeked,
        "hidden": hidden,
    }


def test_r5_3_r5_4_a_callback_option_and_a_member_computed_are_transparent() -> None:
    """R5.3, R5.4: the owner's computed depends on the member's computed node, not on its signal."""
    hub = MessageHub()
    nodes = _owner_and_child(hub)
    names = hub_names(hub)

    write(nodes["page"], "settings")

    assert names == ["child.label", "owner.summary"]
    summary: Derived = nodes["summary"]
    assert peek(summary.node) == "SETTINGS/light"
    assert summary.node.sources == [summary.invalidation, nodes["label"].node, nodes["mode"]]


def test_r5_3_a_sibling_view_models_state_is_tracked() -> None:
    """R5.3: a computed that reads another view-model's state follows it."""
    hub = MessageHub()
    owner = GraphVM("owner", hub)
    sibling = GraphVM("sibling", hub)
    mode = state_node(owner, "mode", "light")
    computed_node(sibling, "echo", lambda: read(mode).upper())
    activate_for_test(sibling)
    names = hub_names(hub)

    write(mode, "dark")

    assert names == ["owner.mode", "sibling.echo"]


def test_r5_5_untracked_and_peek_record_nothing() -> None:
    """R5.5: a computed that reads through peek() or untracked() is not evaluated again."""
    hub = MessageHub()
    nodes = _owner_and_child(hub)
    names = hub_names(hub)

    write(nodes["mode"], "dark")
    write(nodes["page"], "about")

    assert names == ["owner.mode", "owner.summary", "child.label", "owner.summary"]
    assert peek(nodes["peeked"].node) == "home"
    assert peek(nodes["hidden"].node) == "light"


def test_r5_5_a_read_outside_every_frame_records_nothing_and_no_node_depends_on_itself() -> None:
    """R5.5: no frame, no edge; a node that reads itself through a source read gets no self-edge."""
    vm = GraphVM("untracked")
    a = state_node(vm, "a", 1)
    assert read(a) == 1
    assert a.observers == {}
    assert not is_tracking()
    assert is_consumer_read()

    def count_self(_previous: Any) -> Any:
        return (read_source(self_node) or 0) + 1

    self_node = DerivedNode("memo", vm.owner, "self", count_self)
    assert read_derived(self_node) == 1
    assert self_node.sources == []
    assert self_node.observers == {}


def test_r5_5_frame_queries_report_the_running_frame() -> None:
    """R5.5, R6.2: is_tracking, in_evaluation and is_consumer_read see the running frame."""
    seen: list[tuple[bool, bool, bool]] = []

    def probe() -> None:
        seen.append((is_tracking(), in_evaluation(), is_consumer_read()))

    run_frame(RecordingFrame(), probe, evaluation=True)
    run_frame(RecordingFrame(), probe, evaluation=False)
    untracked(probe)
    as_evaluation(probe)
    probe()

    assert seen == [
        (True, True, False),
        (True, False, False),
        (False, False, True),
        (False, True, False),
        (False, False, True),
    ]


def test_r5_4_a_read_of_an_activated_computed_records_an_edge_to_the_computed_only() -> None:
    """R5.4: the edge goes to the computed node, with the version that the frame read."""
    vm = GraphVM("computed")
    x = state_node(vm, "x", 1)
    double = computed_node(vm, "double", lambda: read(x) * 2)
    activate_for_test(vm)
    seen: list[Any] = []
    effect = StubEffect(vm.owner, lambda: seen.append(read(double.node)))

    effect.start()
    assert effect.sources == [double.node]
    assert effect.source_versions == [double.node.version]

    write(x, 2)
    assert seen == [2, 4]


def test_r5_4_a_read_of_a_dirty_computed_records_the_version_after_the_pull() -> None:
    """R5.4, R9.2: the frame records the version that it actually read."""
    vm = GraphVM("pull")
    x = state_node(vm, "x", 1)
    lazy = memo_node(vm, lambda _previous: read(x) + 1)
    frame = RecordingFrame()

    run_frame(frame, lambda: read(lazy.node), evaluation=True)

    assert lazy.node.version == 1
    assert frame.source_versions == [1]


def test_r5_6_a_read_after_disposal_returns_the_last_value_and_records_nothing() -> None:
    """R5.6: the last value without a call; a node never evaluated calls its function each read."""
    vm = GraphVM("disposed")
    x = state_node(vm, "x", 1)
    calls = {"doubled": 0, "never": 0}

    def doubled_value() -> Any:
        calls["doubled"] += 1
        return read(x) * 2

    def never_value(previous: Any) -> Any:
        calls["never"] += 1
        assert previous is None
        return read(x) + 100

    doubled = computed_node(vm, "doubled", doubled_value)
    never = memo_node(vm, never_value)
    activate_for_test(vm)
    calls["doubled"] = 0
    vm.dispose()

    reader = GraphVM("reader")
    seen: list[Any] = []
    effect = StubEffect(
        reader.owner,
        lambda: seen.extend([read(doubled.node), read(x), read(never.node), peek(never.node)]),
    )
    effect.start()

    assert seen == [2, 1, 101, 101]
    assert calls == {"doubled": 0, "never": 2}
    assert not never.node.evaluated
    assert effect.sources == []
    assert doubled.node.observers == {}

    # A baseline of a disposed owner's node evaluates nothing (R5.6).
    baseline(never.node)
    assert not never.node.evaluated
    assert calls == {"doubled": 0, "never": 2}


def test_r18_7_a_read_on_another_thread_is_not_recorded_in_the_open_frame() -> None:
    """R18.7: frames are per thread; another thread sees no running frame."""
    vm = GraphVM("threads")
    s = state_node(vm, "s", 1)
    t = state_node(vm, "t", 2)
    frame = RecordingFrame()
    seen: list[tuple[Any, bool, bool]] = []

    def other_thread() -> None:
        seen.append((read(t), is_tracking(), in_evaluation()))

    def body() -> None:
        read(s)
        worker = threading.Thread(target=other_thread)
        worker.start()
        join_thread(worker)
        assert not worker.is_alive()
        assert is_tracking()
        assert in_evaluation()

    run_frame(frame, body, evaluation=True)

    assert seen == [(2, False, False)]
    assert frame.sources == [s]
    assert t.observers == {}
