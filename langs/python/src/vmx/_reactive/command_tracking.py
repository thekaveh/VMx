"""Tracked command predicates (proposal phase 4: R10.2 to R10.10, R6.6 b, R9.2, R15.1, R16.7).

Each command keeps one :class:`CommandTracking`. The frame of its predicate is
made at the first evaluation, or by a helper of the view-model
(``vmx._reactive.commands``), which names the owner. The raise node is made at
the first ``can_execute()`` or ``blocked_reason()`` call inside a frame, and
every send on the command's ``can_execute_changed`` commits it before the
listeners run, so a frame that asked the command follows each raise of it, also
those for inputs outside the graph (R10.7).

The predicates are tracked only while the internal switch is on
(:func:`_set_tracked_predicates`, proposal §7.1). It is off by default and
separate from native tracking; the commands check :data:`active` before they
call :meth:`CommandTracking.evaluate` or :meth:`CommandTracking.record`. #1580
turns it on.
"""

from __future__ import annotations

import threading
import weakref
from collections.abc import Callable
from typing import ClassVar, Protocol, TypeVar

from vmx._reactive import graph, native
from vmx._reactive.errors import ReactiveWriteError
from vmx._reactive.graph import Frame, FrameKind, LibraryOperation, NodeOwner, QueueEntry
from vmx._reactive.graph import ReactiveNode as Node

#: The internal switch of tracked predicates (proposal §7.1): off by default.
active = False


def _set_tracked_predicates(enabled: bool) -> None:
    """Turn tracked predicates on or off. Until #1580, only tests turn them on."""
    global active
    active = enabled


def _tracked_predicates_enabled() -> bool:
    return active


class CommandFrame(Frame):
    """The frame of a command predicate, which a settle that changes a source raises (R10.3)."""

    frame_kind: ClassVar[FrameKind] = "command"

    def __init__(self, label: str, raise_: weakref.WeakMethod[Callable[[], None]]) -> None:
        super().__init__()
        #: The view-model of a helper's command: its Disposed drops the queued raises (R9.2).
        self.owner: NodeOwner | None = None
        self._label = label
        self._raise = raise_

    def affected(self) -> QueueEntry:
        graph.release_consumer(self)
        label = self._label if self.owner is None else self.owner.label
        return QueueEntry("raise", self.owner, f"{label}:command#{self.index}", self, self._run)

    def _run(self) -> None:
        raise_ = self._raise()
        if raise_ is not None:
            raise_()


#: Guards the frame, the raise node and the released flag of every command. A leaf lock: no user
#: code runs under it.
_SLOTS = threading.Lock()


class CommandTracking:
    """What one command keeps for R10: the frame of its predicate and its raise node."""

    __slots__ = ("_frame", "_label", "_node", "_raise", "_released", "_union", "library")

    def __init__(
        self, label: str, raise_: Callable[[], None], *, parameterized: bool = False
    ) -> None:
        #: The command class: it labels the raises of a command that no view-model owns (R9.6).
        self._label = label
        #: The command's method for one raise (R10.3), held weakly: a node that the predicate
        #: read keeps no dropped command alive.
        self._raise = weakref.WeakMethod(raise_)
        #: A parameterized command keeps the union of the reads since its last raise (R10.2).
        self._union = parameterized
        #: A command that VMx builds for itself: its predicate runs untracked (R10.10).
        self.library = False
        self._frame: CommandFrame | None = None
        self._node: Node | None = None
        self._released = False

    @property
    def released(self) -> bool:
        """True once the command is disposed: it keeps and records nothing (R10.9)."""
        return self._released

    def frame(self) -> CommandFrame | None:
        """The frame, made now when there is none; None for a library or a disposed command."""
        with _SLOTS:
            if self._frame is None and not self.library and not self._released:
                self._frame = CommandFrame(self._label, self._raise)
                if self._union:
                    self._frame.union = set()
            return self._frame

    def evaluate(self, check: Callable[[], bool]) -> bool:
        """Run *check*, the predicate and the reason function, in the command's frame (R10.2).

        It is an evaluation frame, whose reads also count for the running frame.
        *check* turns an exception into False; the reads made before it stay
        (R10.4). A library command's check runs untracked (R10.10). A probe frame
        runs it as its own code, and the command keeps its dependency set (R19.1).
        """
        if graph.is_probing():
            return check()
        frame = self.frame()
        if frame is None:
            return graph.untracked(check)
        return graph.run_frame(frame, check, evaluation=True, pass_through=True)

    def record(self) -> None:
        """Record the raise node in the running frame, if any (R10.7); not once disposed."""
        if not graph.is_tracking():
            return
        with _SLOTS:
            if self._released:
                return
            node = self._node or Node("native", None, "can_execute", 0)
            if not graph.is_probing():
                self._node = node
        graph.track(node)

    def publish(self, send: Callable[[], None]) -> None:
        """One send on ``can_execute_changed``: a library publication (R5.8, R15.2).

        The raise node commits before *send* runs the listeners. Inside an
        evaluation frame *send* still delivers and nothing is committed; when a
        frame read the node, the error goes to the stream-fed route (R16.7).
        """
        node = self._node
        if node is not None and graph.in_evaluation():
            graph._report_stream_fed(
                ReactiveWriteError(
                    f"A raise of {self._label}.can_execute_changed inside an evaluation frame "
                    "commits no node"
                ),
                "A library publication inside an evaluation frame",
            )
            node = None
        self._publish(node, send)

    def release(self, send_final: Callable[[], None]) -> None:
        """The disposal (R10.9): forget the frame, then send the final notification.

        It commits the raise node first, so a frame that asked the command asks
        it again; inside an evaluation frame that commit waits until the
        outermost evaluation returns. The node keeps its edges for that settle.
        """
        with _SLOTS:
            self._released = True
            frame, self._frame = self._frame, None
            node, self._node = self._node, None
        if frame is not None:
            graph.forget_frame(frame)
        if active or native.active or node is not None:
            self._publish(node, send_final)
        else:
            send_final()

    @staticmethod
    def _publish(node: Node | None, send: Callable[[], None]) -> None:
        with LibraryOperation(hold=True):
            if node is not None:
                graph.commit_native((node,))
            send()


class _Tracked(Protocol):
    _tracking: CommandTracking


_CommandT = TypeVar("_CommandT", bound=_Tracked)


def mark_library_command(command: _CommandT) -> _CommandT:
    """Turn the predicate tracking of *command* off and return it (R10.10).

    Every VMx class or helper that builds a command for itself calls it. Such a
    command keeps the triggers and the raises of its chapter, so a tracked
    predicate would add a raise for state that they already report.
    """
    command._tracking.library = True
    return command
