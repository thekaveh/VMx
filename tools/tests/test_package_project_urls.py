"""Package metadata names the documentation site and the repository (#1870)."""

from __future__ import annotations

import json
import re
import xml.etree.ElementTree as ET
from collections.abc import Callable
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SITE = "https://thekaveh.github.io/VMx/"
REPOSITORY = "github.com/thekaveh/VMx"


def _toml_field(text: str, key: str) -> str:
    match = re.search(rf'^{key} = "([^"]*)"', text, re.MULTILINE)
    assert match, f"no {key} field"
    return match.group(1)


def _python() -> tuple[str, str]:
    text = (REPO_ROOT / "langs/python/pyproject.toml").read_text(encoding="utf-8")
    return _toml_field(text, "Documentation"), _toml_field(text, "Repository")


def _rust() -> tuple[str, str]:
    text = (REPO_ROOT / "langs/rust/Cargo.toml").read_text(encoding="utf-8")
    return _toml_field(text, "homepage"), _toml_field(text, "repository")


def _typescript() -> tuple[str, str]:
    data = json.loads((REPO_ROOT / "langs/typescript/package.json").read_text(encoding="utf-8"))
    return data["homepage"], data["repository"]["url"]


def _react() -> tuple[str, str]:
    data = json.loads((REPO_ROOT / "packages/react/package.json").read_text(encoding="utf-8"))
    return data["homepage"], data["repository"]["url"]


def _vue() -> tuple[str, str]:
    data = json.loads((REPO_ROOT / "packages/vue/package.json").read_text(encoding="utf-8"))
    return data["homepage"], data["repository"]["url"]


def _csharp() -> tuple[str, str]:
    root = ET.parse(REPO_ROOT / "langs/csharp/Directory.Build.props").getroot()
    site = root.findtext(".//PackageProjectUrl")
    repository = root.findtext(".//RepositoryUrl")
    assert site is not None and repository is not None
    return site, repository


@pytest.mark.parametrize(
    "reader",
    [_python, _rust, _typescript, _react, _vue, _csharp],
    ids=["python", "rust", "typescript", "react", "vue", "csharp"],
)
def test_package_metadata_names_the_site_and_the_repository(
    reader: Callable[[], tuple[str, str]],
) -> None:
    site, repository = reader()

    assert site.startswith(SITE)
    assert REPOSITORY in repository
