#!/usr/bin/env python3
"""Render a flavor's release conformance evidence as one per-ID Markdown matrix.

Reads each ``conformance-evidence-*.json`` file that ``check-conformance-execution.py``
wrote for one release, and writes one row per library ID and one column per file. The
release jobs of ``release.yml`` attach the matrix and the files to the GitHub Release.

Exit codes:
    0  The matrix is written.
    1  There is no evidence file, or a file is for another flavor or commit, covers other
       IDs than the catalog, or holds an ID that did not pass.
    2  A file, or the catalog, cannot be read, or a file is not conformance evidence.

Usage:
    python3 tools/render-conformance-matrix.py --flavor python \\
        --evidence-dir conformance-evidence --commit SHA --output conformance-matrix-python.md
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any

import conformance_markers as cm

REPO_ROOT = Path(__file__).resolve().parents[1]
CATALOG_REL = Path("spec/12-conformance.md")


def _problems(
    name: str, evidence: dict[str, Any], flavor: str, commit: str, required: set[str]
) -> list[str]:
    ids = evidence["ids"]
    problems = [
        f"{name}: {key} is {evidence[key]!r}, expected {expected!r}"
        for key, expected in (("flavor", flavor), ("commit", commit))
        if evidence[key] != expected
    ]
    problems += [f"{name}: {ident} is not in the catalog" for ident in sorted(set(ids) - required)]
    problems += [f"{name}: {ident} has no entry" for ident in sorted(required - set(ids))]
    problems += [
        f"{name}: {ident} is {ids[ident]['status']}"
        for ident in sorted(ids)
        if ids[ident]["status"] != "passed"
    ]
    return problems


def _cell(entry: dict[str, Any]) -> str:
    kinds = entry.get("exemption")
    return f"{entry['status']} (exempt: {', '.join(kinds)})" if kinds else entry["status"]


def _row(*cells: object) -> str:
    return f"| {' | '.join(str(cell) for cell in cells)} |"


def render_matrix(flavor: str, commit: str, files: list[dict[str, Any]]) -> str:
    """Render checked evidence files, one column each, in the given order."""
    columns = range(1, len(files) + 1)
    lines = [
        f"# {flavor} conformance matrix",
        "",
        f"Commit `{commit}`. Rule: {files[0]['rule']}.",
        "",
        _row("Column", "Toolchain", "Configuration", "Passed"),
        _row(*["---"] * 4),
    ]
    for column, evidence in zip(columns, files, strict=True):
        passed = f"{evidence['counts']['passed']}/{evidence['required']}"
        lines.append(_row(column, evidence["toolchain"], evidence["configuration"], passed))
    lines += ["", _row("ID", *columns), _row("---", *["---"] * len(files))]
    for ident in sorted(files[0]["ids"]):
        lines.append(_row(ident, *(_cell(evidence["ids"][ident]) for evidence in files)))
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--flavor", required=True, choices=sorted(cm.EXEMPTION_FLAVORS.values()))
    parser.add_argument("--evidence-dir", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--repo-root", type=Path, default=REPO_ROOT)
    args = parser.parse_args(argv)

    files: list[dict[str, Any]] = []
    problems: list[str] = []
    path = args.repo_root / CATALOG_REL
    try:
        required = cm.parse_catalog_ids(path)
        for path in sorted(args.evidence_dir.glob("conformance-evidence-*.json")):
            evidence = json.loads(path.read_text(encoding="utf-8"))
            problems += _problems(path.name, evidence, args.flavor, args.commit, required)
            files.append(evidence)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"ERROR: cannot read {path}: {error!r}", file=sys.stderr)
        return 2
    if not files:
        problems.append(f"{args.evidence_dir}: no conformance-evidence-*.json file")
    if problems:
        print(f"FAIL: {len(problems)} problem(s) in the {args.flavor} evidence:", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return 1
    args.output.write_text(render_matrix(args.flavor, args.commit, files), encoding="utf-8")
    print(f"{args.output}: {len(required)} library IDs in {len(files)} cell(s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
