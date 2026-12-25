"""Compare each flavor with the oracle and with the other flavor, step by step."""

from __future__ import annotations

import time
from collections import Counter
from typing import Any

from .normalize import cite_for, normalize


def _mismatch(
    trace_id: str, step: int, field: str, against: str, flavor: str, expected: Any, actual: Any
) -> dict[str, Any]:
    return {
        "id": trace_id,
        "step": step,
        "field": field,
        "against": against,
        "flavor": flavor,
        "expected": expected,
        "actual": actual,
    }


def compare(
    traces: dict[str, Any],
    expected: dict[str, list[dict[str, Any]]],
    python: dict[str, Any],
    typescript: dict[str, Any],
    known_keys: set[tuple[str, int, str, str, str]] | None = None,
    elapsed_seconds: float | None = None,
) -> dict[str, Any]:
    """Return ``{"traces", "steps", "elapsed_seconds", "mismatches", "known", "divergences"}``.

    ``known_keys`` holds ``(trace_id, step, field, against, flavor)`` tuples; a
    matching mismatch is reported under ``known`` and does not fail the run.
    Raises ``ValueError`` when two traces share an id, because the results are
    indexed by id and the later trace would hide the earlier one.
    """
    counts = Counter(trace["id"] for trace in traces["traces"])
    duplicates = sorted(tid for tid, count in counts.items() if count > 1)
    if duplicates:
        raise ValueError(f"duplicate trace ids: {duplicates}")
    started = time.monotonic()
    known_keys = known_keys or set()
    py_by_id = {r["id"]: r["steps"] for r in python["results"]}
    ts_by_id = {r["id"]: r["steps"] for r in typescript["results"]}
    mismatches: list[dict[str, Any]] = []
    known: list[dict[str, Any]] = []
    divergences: dict[tuple[str, str, str], dict[str, Any]] = {}
    steps_total = 0

    def record(item: dict[str, Any]) -> None:
        key = (item["id"], item["step"], item["field"], item["against"], item["flavor"])
        (known if key in known_keys else mismatches).append(item)

    for trace in traces["traces"]:
        tid, domain = trace["id"], trace["domain"]
        exp_steps = expected[tid]
        py_steps = py_by_id[tid]
        ts_steps = ts_by_id[tid]
        for k, exp in enumerate(exp_steps):
            steps_total += 1
            py_step, ts_step = py_steps[k], ts_steps[k]
            actuals = {"python": py_step, "typescript": ts_step}
            normalized = {}
            for flavor, actual in actuals.items():
                norm_error = normalize(domain, flavor, actual["raw_error"])
                normalized[flavor] = norm_error
                if norm_error != exp["error"]:
                    record(_mismatch(tid, k, "error", "oracle", flavor, exp["error"], norm_error))
                if "inner" in exp:
                    norm_inner = normalize(domain, flavor, actual.get("raw_inner", "not_run"))
                    if norm_inner != exp["inner"]:
                        record(
                            _mismatch(tid, k, "inner", "oracle", flavor, exp["inner"], norm_inner)
                        )
                if actual["state"] != exp["state"]:
                    record(
                        _mismatch(tid, k, "state", "oracle", flavor, exp["state"], actual["state"])
                    )
            # Flavor against flavor: normalized outcome, raw state and messages.
            if normalized["python"] != normalized["typescript"]:
                record(
                    _mismatch(
                        tid,
                        k,
                        "error",
                        "python",
                        "typescript",
                        normalized["python"],
                        normalized["typescript"],
                    )
                )
            if (
                py_step["raw_error"] != ts_step["raw_error"]
                and normalized["python"] == normalized["typescript"]
            ):
                key = (py_step["raw_error"], ts_step["raw_error"], normalized["python"])
                entry = divergences.setdefault(
                    key,
                    {
                        "python": py_step["raw_error"],
                        "typescript": ts_step["raw_error"],
                        "class": normalized["python"],
                        "cite": cite_for(domain, "python", py_step["raw_error"]),
                        "count": 0,
                    },
                )
                entry["count"] += 1
            if "inner" in exp and py_step.get("raw_inner") != ts_step.get("raw_inner"):
                if normalize(domain, "python", py_step.get("raw_inner", "not_run")) != normalize(
                    domain, "typescript", ts_step.get("raw_inner", "not_run")
                ):
                    record(
                        _mismatch(
                            tid,
                            k,
                            "inner",
                            "python",
                            "typescript",
                            py_step.get("raw_inner"),
                            ts_step.get("raw_inner"),
                        )
                    )
            if py_step["state"] != ts_step["state"]:
                record(
                    _mismatch(
                        tid, k, "state", "python", "typescript", py_step["state"], ts_step["state"]
                    )
                )
            if py_step["messages"] != ts_step["messages"]:
                record(
                    _mismatch(
                        tid,
                        k,
                        "messages",
                        "python",
                        "typescript",
                        py_step["messages"],
                        ts_step["messages"],
                    )
                )
    elapsed = elapsed_seconds if elapsed_seconds is not None else time.monotonic() - started
    return {
        "traces": len(traces["traces"]),
        "steps": steps_total,
        "elapsed_seconds": round(elapsed, 3),
        "mismatches": mismatches,
        "known": known,
        "divergences": list(divergences.values()),
    }
