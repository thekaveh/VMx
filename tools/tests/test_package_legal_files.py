"""Keep flavor package legal files synchronized with repository sources."""

from __future__ import annotations

from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
PACKAGE_DIRS = (
    ROOT / "langs/python",
    ROOT / "langs/typescript",
    ROOT / "langs/rust",
)
ADAPTERS = (ROOT / "packages/react", ROOT / "packages/vue")


def test_package_legal_files_match_repository_sources() -> None:
    for package_dir in PACKAGE_DIRS:
        for name in ("LICENSE", "NOTICE"):
            assert (package_dir / name).read_bytes() == (ROOT / name).read_bytes()


@pytest.mark.parametrize("adapter", ADAPTERS, ids=lambda path: path.name)
def test_adapter_license_matches_repository_source(adapter: Path) -> None:
    assert (adapter / "LICENSE").read_bytes() == (ROOT / "LICENSE").read_bytes()


@pytest.mark.parametrize("adapter", ADAPTERS, ids=lambda path: path.name)
def test_adapter_notice_matches_repository_source_after_title(adapter: Path) -> None:
    notice = (adapter / "NOTICE").read_bytes().split(b"\n", 1)[1]
    root = (ROOT / "NOTICE").read_bytes().split(b"\n", 1)[1]

    assert notice == root


def test_python_declares_pep_639_license_files() -> None:
    pyproject = (ROOT / "langs/python/pyproject.toml").read_text(encoding="utf-8")

    assert 'license = "Apache-2.0"' in pyproject
    assert 'license-files = ["LICENSE", "NOTICE"]' in pyproject
