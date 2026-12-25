"""Unit tests for tools/render-conformance-matrix.py (#1715)."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
import render_conformance_matrix as rcm

CATALOG = """\
# Conformance

### LIFE-002
### LIFE-001
### ACMD-001
### THEME-001
"""

COMMIT = "a" * 40
IDS = ("LIFE-002", "LIFE-001", "ACMD-001")


def _repo(tmp_path: Path) -> Path:
    (tmp_path / "spec").mkdir()
    (tmp_path / "spec/12-conformance.md").write_text(CATALOG, encoding="utf-8")
    (tmp_path / "evidence").mkdir()
    return tmp_path


def _evidence(repo: Path, cell: str, **changes: Any) -> None:
    data = {
        "flavor": "python",
        "commit": COMMIT,
        "toolchain": f"CPython {cell}",
        "configuration": f"ubuntu-latest {cell}",
        "rule": "an ID passes when it passes",
        "required": len(IDS),
        "counts": {"passed": len(IDS), "failed": 0, "skipped": 0, "missing": 0},
        "ids": {ident: {"status": "passed", "frameworks": {}, "cases": []} for ident in IDS},
        **changes,
    }
    path = repo / f"evidence/conformance-evidence-python-{cell}.json"
    path.write_text(json.dumps(data), encoding="utf-8")


def _statuses(**changes: str | None) -> dict[str, dict[str, str]]:
    """The `ids` of a passing file, with LIFE_001="failed" changed or LIFE_001=None removed."""
    statuses = {ident: "passed" for ident in IDS}
    statuses |= {ident.replace("_", "-"): status for ident, status in changes.items()}
    return {ident: {"status": status} for ident, status in statuses.items() if status}


def _run(repo: Path) -> tuple[int, str]:
    output = repo / "evidence/conformance-matrix-python.md"
    rc = rcm.main(
        [
            *("--flavor", "python", "--evidence-dir", str(repo / "evidence")),
            *("--commit", COMMIT, "--output", str(output), "--repo-root", str(repo)),
        ]
    )
    return rc, output.read_text(encoding="utf-8") if output.exists() else ""


def test_two_cells_render_one_column_each_and_one_row_per_library_id(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    _evidence(repo, "py3.11")
    _evidence(repo, "py3.10")

    rc, matrix = _run(repo)

    assert rc == 0
    assert matrix == (
        "# python conformance matrix\n"
        "\n"
        f"Commit `{COMMIT}`. Rule: an ID passes when it passes.\n"
        "\n"
        "| Column | Toolchain | Configuration | Passed |\n"
        "| --- | --- | --- | --- |\n"
        "| 1 | CPython py3.10 | ubuntu-latest py3.10 | 3/3 |\n"
        "| 2 | CPython py3.11 | ubuntu-latest py3.11 | 3/3 |\n"
        "\n"
        "| ID | 1 | 2 |\n"
        "| --- | --- | --- |\n"
        "| ACMD-001 | passed | passed |\n"
        "| LIFE-001 | passed | passed |\n"
        "| LIFE-002 | passed | passed |\n"
    )
    # A second render reads only the evidence files, not the matrix beside them.
    assert _run(repo) == (0, matrix)


def test_an_exemption_is_named_in_its_cell_alone(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    ids: dict[str, Any] = _statuses()
    ids["LIFE-001"]["exemption"] = ["structural"]
    ids["LIFE-002"]["exemption"] = ["structural", "debug-only"]
    _evidence(repo, "py3.10", ids=ids)
    _evidence(repo, "py3.11")

    rc, matrix = _run(repo)

    assert rc == 0
    assert "| ACMD-001 | passed | passed |\n" in matrix
    assert "| LIFE-001 | passed (exempt: structural) | passed |\n" in matrix
    assert "| LIFE-002 | passed (exempt: structural, debug-only) | passed |\n" in matrix


@pytest.mark.parametrize(
    ("changes", "problem"),
    [
        ({"ids": _statuses(LIFE_099="passed")}, "LIFE-099 is not in the catalog"),
        ({"ids": _statuses(THEME_001="passed")}, "THEME-001 is not in the catalog"),
        ({"ids": _statuses(LIFE_001=None)}, "LIFE-001 has no entry"),
        ({"ids": _statuses(LIFE_001="failed")}, "LIFE-001 is failed"),
        ({"ids": _statuses(LIFE_001="skipped")}, "LIFE-001 is skipped"),
        ({"commit": "b" * 40}, f"commit is '{'b' * 40}', expected '{COMMIT}'"),
        ({"commit": None}, f"commit is None, expected '{COMMIT}'"),
        ({"flavor": "rust"}, "flavor is 'rust', expected 'python'"),
    ],
)
def test_one_bad_cell_fails_and_writes_no_matrix(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], changes: dict[str, Any], problem: str
) -> None:
    repo = _repo(tmp_path)
    _evidence(repo, "py3.10")
    _evidence(repo, "py3.11", **changes)

    assert _run(repo) == (1, "")
    assert capsys.readouterr().err.splitlines() == [
        "FAIL: 1 problem(s) in the python evidence:",
        f"  conformance-evidence-python-py3.11.json: {problem}",
    ]


def test_no_evidence_file_fails(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    repo = _repo(tmp_path)
    assert _run(repo) == (1, "")
    assert "no conformance-evidence-*.json file" in capsys.readouterr().err

    # download-artifact creates no folder when no artifact matches its pattern.
    (repo / "evidence").rmdir()
    assert _run(repo) == (1, "")


@pytest.mark.parametrize("text", ["{", "[]", "{}", '{"ids": {"LIFE-001": {}}}'])
def test_a_file_that_is_not_evidence_exits_2(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], text: str
) -> None:
    repo = _repo(tmp_path)
    path = repo / "evidence/conformance-evidence-python-py3.10.json"
    path.write_text(text, encoding="utf-8")

    assert _run(repo) == (2, "")
    assert str(path) in capsys.readouterr().err


def test_an_unreadable_catalog_exits_2(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    _evidence(repo, "py3.10")
    (repo / "spec/12-conformance.md").unlink()

    assert _run(repo) == (2, "")
