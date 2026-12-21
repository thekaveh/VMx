"""Tests for the differential pilot (ADR-0352, #368)."""

from __future__ import annotations

import importlib.util
import json
import os
import shutil
import subprocess
from pathlib import Path
from typing import Any

import pytest
from differential import run_python
from differential.compare import compare
from differential.generate import generate
from differential.normalize import cite_for, normalize
from differential.oracle import ROWS, collection_apply, expected
from differential.rng import SplitMix64
from differential.shrink import shrink

ROOT = Path(__file__).resolve().parents[2]
NORMALIZATION = ROOT / "tools" / "differential" / "normalization.json"
# The differential job sets this to "1" after it builds TypeScript, so the
# TypeScript runner test runs there instead of skipping.
REQUIRE_TYPESCRIPT = os.environ.get("VMX_DIFFERENTIAL_REQUIRE_TYPESCRIPT") == "1"


def _load_pilot_script() -> Any:
    """Load tools/differential-pilot.py as the module ``differential_pilot``.

    The script imports vmx, so it is loaded here and not in conftest.py: the docs
    job loads that conftest without vmx installed.
    """
    spec = importlib.util.spec_from_file_location(
        "differential_pilot", ROOT / "tools" / "differential-pilot.py"
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


differential_pilot = _load_pilot_script()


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
                assert normalize(domain, "python", step["raw_error"]) == exp["error"], (
                    trace["id"],
                    k,
                )
                if "inner" in exp:
                    inner = normalize(domain, "python", step.get("raw_inner", "not_run"))
                    assert inner == exp["inner"], (trace["id"], k)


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
    # A shrunk trace never takes the id of a generated trace (#2994).
    assert small["id"] == f"shrunk-{trace['id']}"
    assert shrink(small, still_fails)["id"] == small["id"]


def test_comparator_refuses_two_traces_with_one_id() -> None:
    # #2994: results are indexed by id, so a second trace with the same id would
    # replace the first one's results and hide its mismatches.
    traces = generate("collection", 1, 2, 40)
    first = traces["traces"][0]
    traces["traces"].append({**first, "steps": first["steps"][:1]})
    expected_map = {t["id"]: expected(t) for t in traces["traces"]}
    py = run_python.run(traces)
    ts = py | {"flavor": "typescript"}
    with pytest.raises(ValueError, match="duplicate trace ids"):
        compare(traces, expected_map, py, ts)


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


_KNOWN_TRACE = {
    "id": "collection-known-0",
    "domain": "collection",
    "seed": 0,
    "steps": [{"op": "add", "item": "a"}, {"op": "add", "item": "b"}],
}


def _compare_with_known_entries(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, typescript_state: list[str] | None
) -> tuple[int, dict[str, Any]]:
    """Run ``compare`` on one two-step trace with two known entries for step 0.

    The trace has no error step, so the Python results also serve as the
    TypeScript results; ``typescript_state`` replaces the TypeScript state of step 0.
    """
    trace_file = tmp_path / "traces" / "shrunk-collection-known-0.json"
    trace_file.parent.mkdir()
    trace_file.write_text(json.dumps(_KNOWN_TRACE), encoding="utf-8")
    known_file = tmp_path / "known.json"
    known_file.write_text(
        json.dumps(
            [
                {
                    "trace_file": "traces/shrunk-collection-known-0.json",
                    "step": 0,
                    "field": "state",
                    "against": against,
                    "flavor": "typescript",
                }
                for against in ("oracle", "python")
            ]
        ),
        encoding="utf-8",
    )
    monkeypatch.setattr(differential_pilot, "ROOT", tmp_path)
    monkeypatch.setattr(differential_pilot, "KNOWN_FILE", known_file)

    batch = {"format": 1, "traces": [_KNOWN_TRACE]}
    py = run_python.run(batch)
    ts = py | {"flavor": "typescript"}
    if typescript_state is not None:
        ts = _mutate_state(ts, _KNOWN_TRACE["id"], 0, typescript_state)
    paths = {name: tmp_path / f"{name}.json" for name in ("traces", "python", "typescript")}
    for name, data in (("traces", batch), ("python", py), ("typescript", ts)):
        paths[name].write_text(json.dumps(data), encoding="utf-8")
    report_path = tmp_path / "report.json"
    code = differential_pilot.main(
        [
            "compare",
            "--traces",
            str(paths["traces"]),
            "--python",
            str(paths["python"]),
            "--typescript",
            str(paths["typescript"]),
            "--report",
            str(report_path),
        ]
    )
    return code, json.loads(report_path.read_text(encoding="utf-8"))


def test_a_known_entry_moves_its_mismatch_to_known(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    code, report = _compare_with_known_entries(tmp_path, monkeypatch, ["mutated"])
    assert code == 0
    assert report["mismatches"] == []
    assert len(report["known"]) == 2


def test_a_stale_known_entry_fails_the_run(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    code, report = _compare_with_known_entries(tmp_path, monkeypatch, None)
    assert report["mismatches"] == []
    assert report["known"] == []
    assert code == 1
    assert "stale=2" in capsys.readouterr().out


@pytest.mark.skipif(
    not REQUIRE_TYPESCRIPT
    and (shutil.which("node") is None or not (ROOT / "langs/typescript/dist/index.js").exists()),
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
