#!/usr/bin/env python3
"""Differential pilot: generate traces, replay them on Python and TypeScript, compare.

Subcommands: generate, run-python, compare, shrink, pilot. ADR-0352 records the
decision and its stop rule. The package lives in ``tools/differential/``.
"""

from __future__ import annotations

import argparse
import json
import platform
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))

from differential import run_python  # noqa: E402
from differential.compare import compare  # noqa: E402
from differential.generate import generate  # noqa: E402
from differential.oracle import expected  # noqa: E402
from differential.shrink import shrink  # noqa: E402

PKG = HERE / "differential"
TRACE_DIR = PKG / "traces"
KNOWN_FILE = PKG / "known.json"
RUNNER_TS = PKG / "run-typescript.mjs"


def _read(path: str | Path) -> Any:
    return json.loads(Path(path).read_text(encoding="utf-8"))


def _write(path: str | Path, data: Any) -> None:
    Path(path).write_text(json.dumps(data, indent=1, sort_keys=True) + "\n", encoding="utf-8")


def _expected_map(traces: dict[str, Any]) -> dict[str, list[dict[str, Any]]]:
    return {t["id"]: expected(t) for t in traces["traces"]}


def _known(
    traces: dict[str, Any] | None = None,
) -> tuple[set[tuple[str, int, str, str, str]], list[dict[str, Any]]]:
    entries = _read(KNOWN_FILE) if KNOWN_FILE.exists() else []
    keys: set[tuple[str, int, str, str, str]] = set()
    for entry in entries:
        trace = _read(ROOT / entry["trace_file"])
        keys.add((trace["id"], entry["step"], entry["field"], entry["against"], entry["flavor"]))
    return keys, entries


def _run_typescript(traces: dict[str, Any], workdir: Path) -> dict[str, Any]:
    traces_path = workdir / "traces-ts.json"
    out_path = workdir / "typescript.json"
    _write(traces_path, traces)
    subprocess.run(
        ["node", str(RUNNER_TS), str(traces_path), str(out_path)], check=True, cwd=ROOT, timeout=600
    )
    return _read(out_path)


def _run_both(traces: dict[str, Any]) -> tuple[dict[str, Any], dict[str, Any]]:
    with tempfile.TemporaryDirectory() as tmp:
        ts = _run_typescript(traces, Path(tmp))
    return run_python.run(traces), ts


def cmd_generate(args: argparse.Namespace) -> int:
    _write(args.out, generate(args.domain, args.seed, args.count, args.max_steps))
    return 0


def cmd_run_python(args: argparse.Namespace) -> int:
    _write(args.out, run_python.run(_read(args.traces)))
    return 0


def cmd_compare(args: argparse.Namespace) -> int:
    traces = _read(args.traces)
    keys, entries = _known()
    report = compare(
        traces, _expected_map(traces), _read(args.python), _read(args.typescript), keys
    )
    matched = {(m["id"], m["step"], m["field"], m["against"], m["flavor"]) for m in report["known"]}
    stale = [
        e
        for e in entries
        if (_read(ROOT / e["trace_file"])["id"], e["step"], e["field"], e["against"], e["flavor"])
        not in matched
    ]
    if args.report:
        _write(args.report, report)
    counts = (
        f"mismatches={len(report['mismatches'])} known={len(report['known'])} "
        f"divergences={len(report['divergences'])} stale={len(stale)}"
    )
    print(json.dumps({k: report[k] for k in ("traces", "steps", "elapsed_seconds")}), counts)
    for item in report["mismatches"][:10]:
        print("MISMATCH", item)
    return 1 if report["mismatches"] or stale else 0


def _first_failure(traces: dict[str, Any]) -> dict[str, Any] | None:
    py, ts = _run_both(traces)
    report = compare(traces, _expected_map(traces), py, ts)
    return report["mismatches"][0] if report["mismatches"] else None


def cmd_shrink(args: argparse.Namespace) -> int:
    traces = _read(args.traces)
    trace = next(t for t in traces["traces"] if t["id"] == args.id)
    first = _first_failure({"format": 1, "traces": [trace]})
    if first is None:
        print(f"{args.id}: no mismatch to shrink")
        return 1

    def still_fails(candidate: dict[str, Any]) -> bool:
        hit = _first_failure({"format": 1, "traces": [candidate]})
        return hit is not None and (hit["field"], hit["against"], hit["flavor"]) == (
            first["field"],
            first["against"],
            first["flavor"],
        )

    small = shrink(trace, still_fails)
    small["provenance"] = {
        "commit": subprocess.run(
            ["git", "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
            cwd=ROOT,
            check=True,
            timeout=60,
        ).stdout.strip(),
        "python": platform.python_version(),
        "node": subprocess.run(
            ["node", "--version"], capture_output=True, text=True, check=True, timeout=60
        ).stdout.strip(),
        "vmx": _vmx_version(),
        "typescript": _read(ROOT / "langs/typescript/package.json")["version"],
    }
    out = TRACE_DIR / f"{small['id']}.json"
    _write(out, small)
    print(f"wrote {out.relative_to(ROOT)} with {len(small['steps'])} steps")
    return 0


def _vmx_version() -> str:
    result = subprocess.run(
        [sys.executable, "-c", "import vmx; print(vmx.__version__)"],
        capture_output=True,
        text=True,
        check=True,
        timeout=60,
    )
    return result.stdout.strip()


def cmd_pilot(args: argparse.Namespace) -> int:
    started = time.monotonic()
    saved = [_read(p) for p in sorted(TRACE_DIR.glob("*.json"))]
    traces: list[dict[str, Any]] = []
    for domain in ("lifecycle", "collection"):
        traces.extend(generate(domain, args.seed, args.count, args.max_steps)["traces"])
    traces.extend(saved)
    batch = {"format": 1, "traces": traces}
    py, ts = _run_both(batch)
    keys, entries = _known()
    report = compare(batch, _expected_map(batch), py, ts, keys, elapsed_seconds=None)
    matched = {(m["id"], m["step"], m["field"], m["against"], m["flavor"]) for m in report["known"]}
    stale = [
        e
        for e in entries
        if (_read(ROOT / e["trace_file"])["id"], e["step"], e["field"], e["against"], e["flavor"])
        not in matched
    ]
    elapsed = time.monotonic() - started
    summary = {
        "traces": report["traces"],
        "steps": report["steps"],
        "elapsed_seconds": round(elapsed, 3),
        "mismatches": len(report["mismatches"]),
        "known": len(report["known"]),
        "divergences": report["divergences"],
        "stale_known": len(stale),
    }
    print(json.dumps(summary, indent=1, sort_keys=True))
    for item in report["mismatches"][:10]:
        print("MISMATCH", json.dumps(item, sort_keys=True))
    over = elapsed > args.budget_seconds
    if over:
        print(f"over budget: {elapsed:.1f}s > {args.budget_seconds}s")
    return 1 if report["mismatches"] or stale or over else 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    g = sub.add_parser("generate")
    g.add_argument("--domain", required=True, choices=["lifecycle", "collection"])
    g.add_argument("--seed", type=int, required=True)
    g.add_argument("--count", type=int, required=True)
    g.add_argument("--max-steps", type=int, required=True)
    g.add_argument("--out", required=True)
    g.set_defaults(func=cmd_generate)
    r = sub.add_parser("run-python")
    r.add_argument("--traces", required=True)
    r.add_argument("--out", required=True)
    r.set_defaults(func=cmd_run_python)
    c = sub.add_parser("compare")
    c.add_argument("--traces", required=True)
    c.add_argument("--python", required=True)
    c.add_argument("--typescript", required=True)
    c.add_argument("--report")
    c.set_defaults(func=cmd_compare)
    s = sub.add_parser("shrink")
    s.add_argument("--traces", required=True)
    s.add_argument("--id", required=True)
    s.set_defaults(func=cmd_shrink)
    p = sub.add_parser("pilot")
    p.add_argument("--seed", type=int, required=True)
    p.add_argument("--count", type=int, required=True)
    p.add_argument("--max-steps", type=int, default=40)
    p.add_argument("--budget-seconds", type=float, required=True)
    p.set_defaults(func=cmd_pilot)
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
