"""Every copied package version agrees with its one source (#1874).

The tests read the current versions from their sources, so a release edits no test.
"""

from __future__ import annotations

import re
import shutil
from pathlib import Path

import pytest
from scripts.docs.check_docs import (
    AVAILABILITY_PAGES,
    AVAILABILITY_ROWS,
    PUBLISHED_VERSIONS,
    VERSION_COPIES,
    VERSION_SOURCES,
    _package_versions,
    check_package_versions,
)

ROOT = Path(__file__).resolve().parents[2]
VERSIONS = _package_versions(ROOT)
HOME_PAGE = "docs/content/index.md"
TYPESCRIPT_PAGE = "docs/content/flavors/typescript.md"
RUST_ROW = r"(?m)^\| Rust .*\n"


@pytest.fixture
def tree(tmp_path: Path) -> Path:
    """Copy every file that the gate reads."""
    for relative in {
        PUBLISHED_VERSIONS,
        *(manifest for manifest, _ in VERSION_SOURCES.values()),
        *(page for page, _, _ in VERSION_COPIES),
        *AVAILABILITY_PAGES,
    }:
        target = tmp_path / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / relative, target)
    return tmp_path


def _messages(root: Path) -> list[str]:
    return sorted(finding.message for finding in check_package_versions(root))


def _edit(root: Path, relative: str, pattern: str, new: str) -> None:
    """Replace the one match of a pattern in a file."""
    path = root / relative
    text, count = re.subn(pattern, new, path.read_text(encoding="utf-8"))
    assert count == 1, f"{relative}: {pattern} matched {count} times"
    path.write_text(text, encoding="utf-8")


def _stale_copies(key: str, expected: str) -> list[str]:
    """Return one message for each copy of a key whose source changed to `expected`."""
    pages = [page for page, _, keys in VERSION_COPIES for found in keys if found == key]
    if key.partition(".")[2] in AVAILABILITY_ROWS.values():
        pages.extend(AVAILABILITY_PAGES)
    assert pages, f"no page quotes {key}"
    old = VERSIONS[key] or "not published"
    return sorted(f"{page}: {key} is {expected}, the page says {old}" for page in pages)


def test_repository_versions_agree() -> None:
    assert _messages(ROOT) == []


def test_unchanged_copy_tree_has_no_finding(tree: Path) -> None:
    assert _messages(tree) == []


@pytest.mark.parametrize("package", VERSION_SOURCES)
def test_source_bump_names_each_stale_copy(tree: Path, package: str) -> None:
    manifest, pattern = VERSION_SOURCES[package]
    path = tree / manifest
    text = path.read_text(encoding="utf-8")
    match = re.search(pattern, text, re.MULTILINE)
    assert match is not None
    path.write_text(f"{text[: match.start(1)]}99.0.0{text[match.end(1) :]}", encoding="utf-8")

    assert _messages(tree) == _stale_copies(f"source.{package}", "99.0.0")


@pytest.mark.parametrize("package", AVAILABILITY_ROWS.values())
def test_published_bump_names_each_stale_copy(tree: Path, package: str) -> None:
    _edit(tree, PUBLISHED_VERSIONS, rf'(  {package}:) (?:"[^"]+"|null)', r'\1 "99.0.0"')

    assert _messages(tree) == _stale_copies(f"published.{package}", "99.0.0")


def test_version_of_an_unpublished_package_is_a_finding(tree: Path) -> None:
    _edit(tree, PUBLISHED_VERSIONS, r'(  react:) "[^"]+"', r"\1 null")

    assert _messages(tree) == _stale_copies("published.react", "not published")


def test_reworded_copy_is_a_finding(tree: Path) -> None:
    _edit(tree, TYPESCRIPT_PAGE, "Current source: TypeScript", "Source: TypeScript")

    (message,) = _messages(tree)
    assert message.startswith(f"{TYPESCRIPT_PAGE}: version copy not found: Current source")


def test_repeated_copy_is_a_finding(tree: Path) -> None:
    copy = r"(- Current source: TypeScript )(\S+)( implementing .*\n)"
    _edit(tree, TYPESCRIPT_PAGE, copy, r"\1\2\3\g<1>1.0.0\3")

    messages = _messages(tree)
    assert len(messages) == 2
    assert messages[0].endswith("the page says 1.0.0")
    assert messages[1].startswith(f"{TYPESCRIPT_PAGE}: version copy found 2 times: ")


def test_line_wrap_and_line_endings_do_not_matter(tree: Path) -> None:
    _edit(tree, TYPESCRIPT_PAGE, "source: TypeScript ", "source:\n  TypeScript\n  ")
    path = tree / TYPESCRIPT_PAGE
    path.write_bytes(path.read_bytes().replace(b"\n", b"\r\n"))

    assert _messages(tree) == []


def test_prerelease_suffix_is_part_of_the_version(tree: Path) -> None:
    _edit(tree, HOME_PAGE, r"(\| React adapter \| .*?\S) (on npm +\| \S+)", r"\1-rc.1 \2-rc.1")

    assert _messages(tree) == [
        f"{HOME_PAGE}: {key} is {VERSIONS[key]}, the page says {VERSIONS[key]}-rc.1"
        for key in ("published.react", "source.react")
    ]


@pytest.mark.parametrize(
    ("pattern", "new"),
    [
        (RUST_ROW, r"\g<0>| Kotlin | Not yet published | 0.1.0 |\n"),
        (RUST_ROW, r"\g<0>\g<0>"),
        (RUST_ROW, ""),
        (RUST_ROW, "| Rust | 0.1.0 |\n"),
        (r"\| Source line \|", "| Source |"),
    ],
    ids=["new row", "repeated row", "removed row", "missing cell", "renamed column"],
)
def test_changed_availability_table_shape_is_a_finding(tree: Path, pattern: str, new: str) -> None:
    _edit(tree, HOME_PAGE, pattern, new)

    (message,) = _messages(tree)
    assert message.startswith(f"{HOME_PAGE}: the availability table must have one")


@pytest.mark.parametrize(
    ("relative", "pattern", "new", "problem"),
    [
        (PUBLISHED_VERSIONS, "  rust:", "  Rust:", "published must name exactly python, csharp"),
        (PUBLISHED_VERSIONS, r'  swift: "[^"]+"', "  swift: 3.24", "published.swift is 3.24, not"),
        ("langs/rust/Cargo.toml", r"\nversion = ", "\nversion=", "expected one source version"),
    ],
)
def test_unreadable_source_is_a_finding(
    tree: Path, relative: str, pattern: str, new: str, problem: str
) -> None:
    _edit(tree, relative, pattern, new)

    (message,) = _messages(tree)
    assert message.startswith(f"{relative}: {problem}")
