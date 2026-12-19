"""Expected results for a trace, from the spec and its lifecycle fixture.

The generator never decides an outcome the spec does not state. Lifecycle rows
come from ``spec/fixtures/lifecycle-transitions.json``; collection semantics come
from spec chapter 21 and ADR-0096.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

FIXTURE = Path(__file__).resolve().parents[2] / "spec" / "fixtures" / "lifecycle-transitions.json"
INITIAL = "Destructed"


def _load_rows() -> dict[tuple[str, str], dict[str, Any]]:
    data = json.loads(FIXTURE.read_text(encoding="utf-8"))
    return {(row["from"], row["via"]): row for row in data["transitions"]}


ROWS: dict[tuple[str, str], dict[str, Any]] = _load_rows()


def _lifecycle_step(state: str, step: dict[str, Any]) -> tuple[dict[str, Any], str]:
    op = step["op"]
    inner = step.get("inner")
    hook = step.get("hook")
    row = ROWS[(state, op)]
    result: dict[str, Any] = {}
    if not row["legal"]:
        result = {"error": "illegal_transition", "state": state}
        if inner is not None:
            result["inner"] = "not_run"
        return result, state
    if row["to_intermediate"] is None:
        result = {"error": "ok", "state": row["to_final"]}
        if inner is not None:
            result["inner"] = "not_run"
        return result, row["to_final"]
    # A transition with an intermediate state runs its hook.
    if hook == "throw":
        result = {"error": "hook_failure", "state": state}
        if inner is not None:
            result["inner"] = "not_run"
        return result, state
    if inner is not None:
        inner_row = ROWS[(row["to_intermediate"], inner)]
        if inner_row["legal"]:
            result = {"error": "ok", "state": "Disposed", "inner": "ok"}
            return result, "Disposed"
        result = {"error": "ok", "state": row["to_final"], "inner": "illegal_transition"}
        return result, row["to_final"]
    return {"error": "ok", "state": row["to_final"]}, row["to_final"]


def collection_apply(items: list[str], step: dict[str, Any]) -> tuple[str, list[str]]:
    """Apply one collection step to a list model; return (error class, new items)."""
    op = step["op"]
    new = list(items)
    count = len(new)
    if op == "add":
        new.append(step["item"])
        return "ok", new
    if op == "remove":
        if step["item"] not in new:
            return "missing", items
        new.remove(step["item"])
        return "ok", new
    if op == "remove_at":
        index = step["index"]
        if not 0 <= index < count:
            return "bounds", items
        del new[index]
        return "ok", new
    if op == "replace":
        index = step["index"]
        if not 0 <= index < count:
            return "bounds", items
        new[index] = step["item"]
        return "ok", new
    if op == "replace_all":
        return "ok", list(step["items"])
    if op == "move":
        src, dst = step["from"], step["to"]
        if not (0 <= src < count and 0 <= dst < count):
            return "bounds", items
        if src == dst:
            return "ok", new
        item = new.pop(src)
        new.insert(dst, item)
        return "ok", new
    if op == "clear":
        return "ok", []
    raise ValueError(f"unknown collection op {op!r}")


def expected(trace: dict[str, Any]) -> list[dict[str, Any]]:
    """One expected ``{"error", "state"}`` per step, plus ``inner`` where the step has one."""
    out: list[dict[str, Any]] = []
    if trace["domain"] == "lifecycle":
        state = INITIAL
        for step in trace["steps"]:
            result, state = _lifecycle_step(state, step)
            out.append(result)
        return out
    items: list[str] = []
    for step in trace["steps"]:
        error, items = collection_apply(items, step)
        out.append({"error": error, "state": list(items)})
    return out
