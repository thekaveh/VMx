"""Replay pilot traces on the Python library and record each step's raw outcome."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from vmx.collections.serviced_observable_collection import ServicedObservableCollection
from vmx.components.builders import ComponentVMBuilder
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub


class HookFailure(Exception):  # noqa: N818 - the name is the raw outcome in normalization.json
    """Raised by a lifecycle hook when a trace asks for a failing hook."""


_ERROR_ORDER: tuple[type[BaseException], ...] = (
    StatusTransitionError,
    HookFailure,
    IndexError,
    ValueError,
)


def error_name(exc: BaseException) -> str:
    for cls in _ERROR_ORDER:
        if isinstance(exc, cls):
            return cls.__name__
    return type(exc).__name__


class _Hook:
    """One-shot slot: the first hook call of a step takes the pending action."""

    def __init__(self) -> None:
        self.pending: tuple[str, str | None] | None = None
        self.inner_raw: str | None = None
        self.vm: Any = None

    def __call__(self) -> None:
        action, self.pending = self.pending, None
        if action is None:
            return
        kind, op = action
        if kind == "throw":
            raise HookFailure("hook failure")
        try:
            getattr(self.vm, op)()
            self.inner_raw = "ok"
        except Exception as exc:
            self.inner_raw = error_name(exc)


def _lifecycle_trace(trace: dict[str, Any]) -> dict[str, Any]:
    hub = MessageHub()
    hook = _Hook()
    builder = (
        ComponentVMBuilder()
        .name("diff-vm")
        .services(hub, RxDispatcher.immediate())
        .on_construct(hook)
        .on_destruct(hook)
    )
    vm = builder.build()
    hook.vm = vm
    seen: list[str] = []

    def on_message(message: object) -> None:
        if isinstance(message, ConstructionStatusChangedMessage) and message.sender is vm:
            seen.append(message.status.name.title())

    subscription = hub.messages.subscribe(on_message)
    results: list[dict[str, Any]] = []
    for step in trace["steps"]:
        seen.clear()
        if "hook" in step:
            hook.pending = ("throw", None)
        elif "inner" in step:
            hook.pending = ("inner", step["inner"])
        else:
            hook.pending = None
        hook.inner_raw = None
        raw = "ok"
        try:
            getattr(vm, step["op"])()
        except Exception as exc:
            raw = error_name(exc)
        hook.pending = None
        out: dict[str, Any] = {
            "raw_error": raw,
            "state": vm.status.name.title(),
            "messages": list(seen),
        }
        if "inner" in step:
            out["raw_inner"] = hook.inner_raw or "not_run"
        results.append(out)
    subscription.dispose()
    vm.dispose()
    return {"id": trace["id"], "steps": results}


def _collection_trace(trace: dict[str, Any]) -> dict[str, Any]:
    coll: ServicedObservableCollection[str] = ServicedObservableCollection()
    seen: list[dict[str, Any]] = []

    def on_message(message: object) -> None:
        if isinstance(message, CollectionChangedMessage):
            seen.append(
                {
                    "action": message.action,
                    "index": message.index,
                    "old_index": message.old_index,
                    "new_index": message.new_index,
                    "old_items": list(message.old_items),
                    "new_items": list(message.new_items),
                }
            )

    subscription = coll.on_collection_changed.subscribe(on_message)
    ops: dict[str, Callable[[dict[str, Any]], None]] = {
        "add": lambda s: coll.append(s["item"]),
        "remove": lambda s: coll.remove(s["item"]),
        "remove_at": lambda s: coll.remove_at(s["index"]),
        "replace": lambda s: coll.replace(s["index"], s["item"]),
        "replace_all": lambda s: coll.replace_all(s["items"]),
        "move": lambda s: coll.move(s["from"], s["to"]),
        "clear": lambda s: coll.clear(),
    }
    results: list[dict[str, Any]] = []
    for step in trace["steps"]:
        seen.clear()
        raw = "ok"
        try:
            ops[step["op"]](step)
        except Exception as exc:
            raw = error_name(exc)
        results.append({"raw_error": raw, "state": list(coll.snapshot()), "messages": list(seen)})
    subscription.dispose()
    return {"id": trace["id"], "steps": results}


def run(traces: dict[str, Any]) -> dict[str, Any]:
    """Replay every trace on a fresh object; return ``{"flavor", "results"}``."""
    results = []
    for trace in traces["traces"]:
        if trace["domain"] == "lifecycle":
            results.append(_lifecycle_trace(trace))
        else:
            results.append(_collection_trace(trace))
    return {"flavor": "python", "results": results}
