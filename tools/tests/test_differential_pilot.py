"""Tests for the differential pilot (ADR-0352, #368)."""

from __future__ import annotations

import json
import shutil
import subprocess
from pathlib import Path
from typing import Any

import pytest
from differential import run_python
from differential.compare import compare
from differential.generate import generate
from differential.normalize import cite_for
from differential.oracle import ROWS, collection_apply, expected
from differential.rng import SplitMix64
from differential.shrink import shrink

ROOT = Path(__file__).resolve().parents[2]
NORMALIZATION = ROOT / "tools" / "differential" / "normalization.json"


def _mutate_state(results: dict[str, Any], trace_id: str, step: int, state: Any) -> dict[str, Any]:
    copied = json.loads(json.dumps(results))
    for result in copied["results"]:
        if result["id"] == trace_id:
            result["steps"][step]["state"] = state
    return copied


def test_splitmix64_seed_zero_matches_the_published_values() -> None:
    rng = SplitMix64(0)
    assert rng.next() == 0xE220A8397B1DCDAF
    assert rng.next() == 0x6E789E6AA1B965F4


def test_one_seed_gives_identical_bytes_and_another_differs() -> None:
    first = json.dumps(generate("lifecycle", 7, 50, 40), sort_keys=True)
    again = json.dumps(generate("lifecycle", 7, 50, 40), sort_keys=True)
    other = json.dumps(generate("lifecycle", 8, 50, 40), sort_keys=True)
    assert first == again
    assert first != other


def test_generated_traces_reach_every_fixture_row_and_outcome_class() -> None:
    lifecycle = generate("lifecycle", 1, 200, 40)
    reached_rows: set[tuple[str, str]] = set()
    classes: set[str] = set()
    for trace in lifecycle["traces"]:
        state = "Destructed"
        for step, outcome in zip(trace["steps"], expected(trace), strict=True):
            reached_rows.add((state, step["op"]))
            row = ROWS[(state, step["op"])]
            # An inner operation is looked up from the transient state the hook runs in.
            if (
                row["legal"]
                and row["to_intermediate"]
                and "inner" in step
                and step.get("hook") != "throw"
            ):
                reached_rows.add((row["to_intermediate"], step["inner"]))
            classes.add(outcome["error"])
            if "inner" in outcome:
                classes.add(f"inner:{outcome['inner']}")
            state = outcome["state"]
    assert reached_rows == set(ROWS)
    assert {"illegal_transition", "hook_failure", "inner:ok"} <= classes

    collection = generate("collection", 1, 200, 40)
    seen: set[str] = set()
    for trace in collection["traces"]:
        items: list[str] = []
        for step in trace["steps"]:
            if step["op"] == "clear" and not items:
                seen.add("empty_clear")
            if step["op"] == "move" and step["from"] == step["to"] and step["from"] < len(items):
                seen.add("equal_index_move")
            error, items = collection_apply(items, step)
            seen.add(error)
    assert {"bounds", "missing", "equal_index_move", "empty_clear"} <= seen


def test_python_runner_matches_the_oracle_on_fifty_traces_per_domain() -> None:
    for domain in ("lifecycle", "collection"):
        traces = generate(domain, 3, 50, 40)
        results = run_python.run(traces)
        by_id = {r["id"]: r["steps"] for r in results["results"]}
        for trace in traces["traces"]:
            for k, exp in enumerate(expected(trace)):
                step = by_id[trace["id"]][k]
                assert step["state"] == exp["state"], (trace["id"], k)


def test_comparator_names_a_state_mutation_by_id_step_field_and_flavor() -> None:
    traces = generate("collection", 2, 20, 10)
    expected_map = {t["id"]: expected(t) for t in traces["traces"]}
    py = run_python.run(traces)
    target = traces["traces"][0]["id"]
    ts = _mutate_state(py | {"flavor": "typescript"}, target, 0, ["mutated"])
    report = compare(traces, expected_map, py, ts)
    hits = [
        m
        for m in report["mismatches"]
        if m["id"] == target and m["step"] == 0 and m["field"] == "state"
    ]
    assert hits, report["mismatches"][:3]
    assert {m["flavor"] for m in hits} == {"typescript"}


def test_comparator_names_an_oracle_error_disagreement() -> None:
    traces = generate("collection", 2, 5, 6)
    expected_map = {t["id"]: expected(t) for t in traces["traces"]}
    py = run_python.run(traces)
    ts = run_python.run(traces) | {"flavor": "typescript"}
    tid = traces["traces"][0]["id"]
    expected_map[tid][0] = {"error": "bounds", "state": []}
    report = compare(traces, expected_map, py, ts)
    assert any(
        m["against"] == "oracle" and m["field"] == "error" and m["id"] == tid
        for m in report["mismatches"]
    )


def test_shrinker_reduces_a_trace_to_the_step_that_still_fails() -> None:
    trace = generate("collection", 4, 1, 40)["traces"][0]
    trace["steps"] = [{"op": "clear"}] * 39 + [{"op": "move", "from": 0, "to": 1}]

    def still_fails(candidate: dict[str, Any]) -> bool:
        return any(step["op"] == "move" and step["from"] == 0 for step in candidate["steps"])

    small = shrink(trace, still_fails)
    assert small["steps"] == [{"op": "move", "from": 0, "to": 1}]


def test_every_cite_in_normalization_exists() -> None:
    rows = json.loads(NORMALIZATION.read_text(encoding="utf-8"))
    for row in rows:
        assert (ROOT / row["cite"]).is_file(), row["cite"]
        assert (
            cite_for(
                row["domain"], row["flavor"] if row["flavor"] != "both" else "python", row["raw"]
            )
            == row["cite"]
        )


@pytest.mark.skipif(
    shutil.which("node") is None or not (ROOT / "langs/typescript/dist/index.js").exists(),
    reason="needs node and a built langs/typescript/dist",
)
def test_typescript_runner_agrees_with_python_on_twenty_traces_per_domain(tmp_path: Path) -> None:
    for domain in ("lifecycle", "collection"):
        traces = generate(domain, 5, 20, 40)
        traces_path = tmp_path / f"{domain}.json"
        out_path = tmp_path / f"{domain}-ts.json"
        traces_path.write_text(json.dumps(traces), encoding="utf-8")
        subprocess.run(
            [
                "node",
                str(ROOT / "tools/differential/run-typescript.mjs"),
                str(traces_path),
                str(out_path),
            ],
            check=True,
            cwd=ROOT,
            timeout=600,
        )
        ts = json.loads(out_path.read_text(encoding="utf-8"))
        report = compare(
            traces, {t["id"]: expected(t) for t in traces["traces"]}, run_python.run(traces), ts
        )
        assert report["mismatches"] == [], report["mismatches"][:3]
