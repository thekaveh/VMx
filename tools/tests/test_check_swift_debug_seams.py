"""Unit tests for tools/check-swift-debug-seams.py."""

from __future__ import annotations

from pathlib import Path

import check_swift_debug_seams as csds

REPO_ROOT = Path(__file__).resolve().parents[2]
SOURCES = "langs/swift/Sources/VMx"


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def test_reports_a_seam_outside_a_debug_block(tmp_path, capsys) -> None:
    _write(tmp_path / SOURCES / "A.swift", "final class A {\n    var probeForTesting = 0\n}\n")

    assert csds.main(["--root", str(tmp_path)]) == 1
    captured = capsys.readouterr()
    assert f"{SOURCES}/A.swift:2: var probeForTesting = 0" in captured.out
    assert "#if DEBUG" in captured.err


def test_a_seam_inside_a_debug_block_passes(tmp_path, capsys) -> None:
    _write(
        tmp_path / SOURCES / "A.swift",
        "final class A {\n    #if DEBUG\n        var probeForTesting = 0\n    #endif\n}\n",
    )

    assert csds.main(["--root", str(tmp_path)]) == 0
    assert "OK" in capsys.readouterr().out


def test_reports_a_seam_in_the_else_branch(tmp_path) -> None:
    _write(
        tmp_path / SOURCES / "A.swift",
        "#if DEBUG\nlet a = 1\n#else\nlet probeForTesting = 0\n#endif\n",
    )

    assert csds.findings(tmp_path) == [f"{SOURCES}/A.swift:4: let probeForTesting = 0"]


def test_a_nested_block_inside_debug_passes_and_a_comment_is_skipped(tmp_path) -> None:
    _write(
        tmp_path / SOURCES / "A.swift",
        "// probeForTesting is a seam\n#if DEBUG\n#if os(macOS)\nlet probeForTesting = 0\n"
        "#endif\n#endif\n#if os(macOS)\nlet otherForTesting = 0\n#endif\n",
    )

    assert csds.findings(tmp_path) == [f"{SOURCES}/A.swift:8: let otherForTesting = 0"]


def test_the_repository_has_no_seam_outside_a_debug_block() -> None:
    assert csds.findings(REPO_ROOT) == []


def test_the_swift_workflow_runs_the_check() -> None:
    workflow = (REPO_ROOT / ".github/workflows/swift.yml").read_text(encoding="utf-8")
    assert "run: python3 tools/check-swift-debug-seams.py\n" in workflow
    assert '- "tools/check-swift-debug-seams.py"' in workflow
