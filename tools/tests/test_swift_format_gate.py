"""The swift workflow checks Swift formatting with a pinned toolchain (#1823)."""

from __future__ import annotations

import json
from pathlib import Path

import check_swift_subscript_chains as cssc

REPO_ROOT = Path(__file__).resolve().parents[2]
PATHS = " ".join((*cssc.ROOT_FILES, *cssc.SWIFT_DIRS))


def test_the_swift_workflow_formats_and_lints_the_checked_paths() -> None:
    workflow = (REPO_ROOT / ".github/workflows/swift.yml").read_text(encoding="utf-8")
    assert "      - name: Check Swift formatting\n" in workflow
    assert "DEVELOPER_DIR: /Applications/Xcode_16.0.app/Contents/Developer\n" in workflow
    assert f"swift format format --in-place --recursive --parallel {PATHS}\n" in workflow
    assert f"swift format lint --strict --recursive --parallel {PATHS}\n" in workflow
    assert "name: swift-format-patch\n" in workflow
    assert '- ".swift-format"\n' in workflow


def test_the_swift_format_config_keeps_public_names_and_the_indent() -> None:
    config = json.loads((REPO_ROOT / ".swift-format").read_text(encoding="utf-8"))
    assert config["indentation"] == {"spaces": 4}
    assert config["lineLength"] == 100
    assert config["rules"]["AlwaysUseLowerCamelCase"] is False
    assert config["rules"]["ReplaceForEachWithForLoop"] is False
