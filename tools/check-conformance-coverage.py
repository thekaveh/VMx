#!/usr/bin/env python3
"""Cross-language conformance coverage check.

Parses spec/12-conformance.md for every `XXX-NNN` conformance ID, then walks each
active language's conformance test directory (registered in `_SCRAPERS`) and verifies
every ID has a matching test. Reports gaps to stdout and returns a non-zero exit code
if any language passed via --require has gaps or markers for IDs absent from the
catalog (ORPHAN, or BOGUS for a declared subset), or if a required language has no
conformance directory at all. A required Swift test whose name omits its marked ID in
title case (`testLife015...` for `LIFE-015`) also fails, so `swift test --filter Life015`
selects every test of that ID.

Exit codes:
    0  All required languages at full coverage with no stray markers (or no --require
       given).
    1  At least one required language has conformance gaps or stray markers, or a
       required Swift test name omits its marked ID.
    2  Catalog file not found or declares an ID under more than one heading,
       required language has no conformance directory, or invalid --require
       argument. A catalog error exits 2 with or without --require.

Usage:
    python3 tools/check-conformance-coverage.py [--repo-root PATH] [--require LANG ...]

Examples:
    # Default: parse and report; fails only on a catalog error (exit 2)
    python3 tools/check-conformance-coverage.py

    # Require python and csharp to have full coverage
    python3 tools/check-conformance-coverage.py --require python --require csharp

    # CI mode: enforce every full-parity flavor
    python3 tools/check-conformance-coverage.py \
        --require python --require csharp --require typescript --require swift --require rust
"""

import argparse
import sys
from collections.abc import Callable, Iterable
from pathlib import Path

from conformance_markers import (
    NON_CONFORMANCE_PREFIXES,
    RUST_COMMENT_MARKER_PATTERN,
    SWIFT_COMMENT_MARKER_PATTERN,
    csharp_marker_ids,
    find_duplicate_catalog_ids,
    mask_rust_non_code,
    mask_swift_block_comments,
    parse_catalog_ids,
    python_marker_ids,
    rust_marker_attaches_to_test,
    swift_attached_test_name,
    swift_marker_attaches_to_test,
    typescript_marker_ids,
)

# ─── directory scrapers ───────────────────────────────────────────────


def scrape_python_conformance_ids(directory: Path) -> set[str]:
    """Scrape Python conformance IDs, ignoring any marker preceded by # on the same line."""
    ids: set[str] = set()
    for path in directory.rglob("*.py"):
        ids |= python_marker_ids(path.read_text(encoding="utf-8"))
    return ids


def scrape_csharp_conformance_ids(directory: Path) -> set[str]:
    """Scrape C# conformance IDs, ignoring markers inside /* */ blocks or after // on a line."""
    ids: set[str] = set()
    for path in directory.rglob("*.cs"):
        ids |= csharp_marker_ids(path.read_text(encoding="utf-8"))
    return ids


def scrape_typescript_conformance_ids(directory: Path) -> set[str]:
    """Scrape TypeScript conformance IDs, ignoring markers in /* */ blocks or after //."""
    ids: set[str] = set()
    for path in directory.rglob("*.ts"):
        ids |= typescript_marker_ids(path.read_text(encoding="utf-8"))
    return ids


def scrape_swift_conformance_ids(directory: Path) -> set[str]:
    """Scrape Swift conformance IDs from doc-comment markers.

    A marker is a line where `///` or `//` is immediately followed (with optional
    whitespace) by a conformance ID of the form `[A-Z]{3,6}-NNN`.  This matches
    the Swift test convention of annotating each test function with:

        /// LIFE-001 — description
        func testLife001...() { ... }

    Because the doc-comment IS the marker in Swift (unlike other flavors where
    a real code annotation is used), comment-form markers are intentionally valid.
    To avoid counting file-summary comments as coverage, the marker must attach
    to a Swift test function: only comment/attribute lines may appear between the
    marker and a following ``func test...`` declaration. A marker inside a block
    comment does not count; Swift block comments nest.
    """
    ids: set[str] = set()
    for path in directory.rglob("*.swift"):
        lines = mask_swift_block_comments(path.read_text(encoding="utf-8")).splitlines()
        for index, line in enumerate(lines):
            match = SWIFT_COMMENT_MARKER_PATTERN.match(line)
            if match is None or not swift_marker_attaches_to_test(lines, index):
                continue
            ident = match.group(1)
            if ident.split("-", 1)[0] in NON_CONFORMANCE_PREFIXES:
                continue  # audit finding-id reference (e.g. VMX-002), not a conformance marker
            ids.add(ident)
    return ids


def find_swift_name_mismatches(directory: Path) -> list[tuple[str, str, str]]:
    """Return (file, ID, test name) for each marked Swift test whose name omits the ID.

    The name must hold the ID in title case (`LIFE-015` -> `Life015`). A marker
    inside a block comment is not checked; Swift block comments nest.
    """
    mismatches: list[tuple[str, str, str]] = []
    for path in directory.rglob("*.swift"):
        lines = mask_swift_block_comments(path.read_text(encoding="utf-8")).splitlines()
        for index, line in enumerate(lines):
            match = SWIFT_COMMENT_MARKER_PATTERN.match(line)
            if match is None:
                continue
            ident = match.group(1)
            prefix, number = ident.split("-", 1)
            if prefix in NON_CONFORMANCE_PREFIXES:
                continue
            name = swift_attached_test_name(lines, index)
            if name is None or f"{prefix.title()}{number}" in name:
                continue
            mismatches.append((str(path.relative_to(directory)), ident, name))
    return sorted(mismatches)


def scrape_rust_conformance_ids(directory: Path) -> set[str]:
    """Scrape Rust conformance IDs from doc-comment markers attached to tests."""
    ids: set[str] = set()
    for path in directory.rglob("*.rs"):
        text = mask_rust_non_code(path.read_text(encoding="utf-8"))
        lines = text.splitlines()
        for index, line in enumerate(lines):
            match = RUST_COMMENT_MARKER_PATTERN.match(line)
            if match is None or not rust_marker_attaches_to_test(lines, index):
                continue
            ident = match.group(1)
            if ident.split("-", 1)[0] in NON_CONFORMANCE_PREFIXES:
                continue
            ids.add(ident)
    return ids


def load_subset_manifest(manifest_path: Path) -> set[str]:
    """Load the sorted list of IDs from a subset manifest file.

    Lines starting with `#` are treated as comments and ignored.
    Blank lines are skipped.
    """
    ids: set[str] = set()
    for line in manifest_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line and not line.startswith("#"):
            ids.add(line)
    return ids


# ─── coverage math ────────────────────────────────────────────────────


def compute_gaps(
    catalog: set[str],
    coverage: dict[str, set[str]],
    subsets: dict[str, set[str]] | None = None,
) -> dict[str, set[str]]:
    """Return {language: problematic_ids} for every language with issues.

    For full-parity languages: problematic = catalog - coverage (missing IDs).
    For subset languages (those present in `subsets`): problematic is the union of
      - bogus:    test IDs not in the catalog (typos / invalid references)
      - unlisted: test IDs in the catalog but absent from the manifest
      - untested: manifest IDs with no corresponding test marker
    """
    _subsets = subsets or {}
    result: dict[str, set[str]] = {}
    for lang, found in coverage.items():
        if lang in _subsets:
            manifest = _subsets[lang]
            bogus = found - catalog
            unlisted = (found & catalog) - manifest
            untested = manifest - found
            problematic = bogus | unlisted | untested
        else:
            problematic = catalog - found
        if problematic:
            result[lang] = problematic
    return result


# ─── language registry ────────────────────────────────────────────────

# To add a new language: define a regex pattern matching its conformance-mark syntax,
# add a thin scraper wrapper, and register `(rel_dir, scraper, manifest_rel)` here
# under the language key.  `manifest_rel` is `None` for full-parity languages; for
# subset languages it is the repo-root-relative path to the subset manifest file.
# The CLI's `--require` automatically picks up the new key via `choices`.
_SCRAPERS: dict[str, tuple[str, Callable[[Path], set[str]], str | None]] = {
    "python": ("langs/python/tests/conformance", scrape_python_conformance_ids, None),
    "csharp": (
        "langs/csharp/tests/VMx.Conformance.Tests",
        scrape_csharp_conformance_ids,
        None,
    ),
    "typescript": (
        "langs/typescript/tests/conformance",
        scrape_typescript_conformance_ids,
        None,
    ),
    "swift": (
        "langs/swift/Tests/VMxTests",
        scrape_swift_conformance_ids,
        None,
    ),
    "rust": (
        "langs/rust/tests/conformance",
        scrape_rust_conformance_ids,
        None,
    ),
}


def collect_coverage(
    repo_root: Path,
) -> tuple[dict[str, set[str]], dict[str, set[str]]]:
    """Walk every known language's conformance test directory and report IDs found.

    Returns a pair ``(coverage, subsets)`` where:

    - ``coverage`` maps each language to its set of scraped test IDs.
    - ``subsets`` maps subset languages (those with a ``manifest_rel`` entry in
      ``_SCRAPERS``) to their declared manifest IDs, loaded from the manifest
      file if it is present.

    Languages whose conformance directory does not exist are skipped silently
    (absence simply means "not yet implementing conformance").
    """
    coverage: dict[str, set[str]] = {}
    subsets: dict[str, set[str]] = {}
    for lang, (rel_dir, scraper, manifest_rel) in _SCRAPERS.items():
        directory = repo_root / rel_dir
        if not directory.is_dir():
            continue
        coverage[lang] = scraper(directory)
        if manifest_rel is not None:
            manifest_path = repo_root / manifest_rel
            if manifest_path.is_file():
                subsets[lang] = load_subset_manifest(manifest_path)
    return coverage, subsets


# ─── reporting ────────────────────────────────────────────────────────


def render_report(
    catalog: set[str],
    coverage: dict[str, set[str]],
    gaps: dict[str, set[str]],
    subsets: dict[str, set[str]] | None = None,
) -> str:
    _subsets = subsets or {}
    lines: list[str] = []
    lines.append(f"Conformance catalog: {len(catalog)} IDs")
    if not coverage:
        lines.append("No language conformance directories found.")
        return "\n".join(lines)
    for lang in sorted(coverage):
        found = coverage[lang]
        if lang in _subsets:
            manifest = _subsets[lang]
            covered = found & manifest
            bogus = found - catalog
            unlisted = (found & catalog) - manifest
            untested = manifest - found
            lines.append(f"  {lang}: {len(covered)}/{len(manifest)} (declared subset)")
            if bogus:
                lines.append(
                    f"    BOGUS ({len(bogus)}): "
                    + ", ".join(sorted(bogus))
                    + " (test IDs not in the catalog)"
                )
            if unlisted:
                lines.append(
                    f"    UNLISTED ({len(unlisted)}): "
                    + ", ".join(sorted(unlisted))
                    + " (test IDs not declared in the subset manifest)"
                )
            if untested:
                lines.append(
                    f"    UNTESTED ({len(untested)}): "
                    + ", ".join(sorted(untested))
                    + " (manifest IDs with no test marker)"
                )
        else:
            covered = found & catalog
            orphans = found - catalog
            missing = gaps.get(lang, set())
            lines.append(f"  {lang}: {len(covered)}/{len(catalog)} covered")
            if missing:
                lines.append(f"    MISSING ({len(missing)}): " + ", ".join(sorted(missing)))
            if orphans:
                lines.append(
                    f"    ORPHAN ({len(orphans)}): "
                    + ", ".join(sorted(orphans))
                    + " (tests reference IDs not in the catalog)"
                )
    return "\n".join(lines)


# ─── CLI ──────────────────────────────────────────────────────────────


def main(argv: Iterable[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--repo-root",
        default=str(Path(__file__).resolve().parents[1]),
        help="Repository root (default: the parent of this script).",
    )
    parser.add_argument(
        "--require",
        action="append",
        default=[],
        choices=list(_SCRAPERS.keys()),
        help=(
            "Language(s) that MUST have full conformance coverage and no markers for IDs "
            "absent from the catalog; tool exits 1 on any gap or stray marker. "
            "Omitting --require makes the tool report-only: it exits 0 unless the "
            "catalog is missing or declares an ID twice (exit 2). "
            "May be passed multiple times."
        ),
    )
    args = parser.parse_args(list(argv) if argv is not None else None)

    repo_root = Path(args.repo_root).resolve()
    catalog_path = repo_root / "spec" / "12-conformance.md"
    if not catalog_path.is_file():
        print(f"ERROR: catalog not found at {catalog_path}", file=sys.stderr)
        return 2

    duplicates = find_duplicate_catalog_ids(catalog_path)
    if duplicates:
        print(
            "ERROR: catalog IDs declared by more than one heading: " + ", ".join(duplicates),
            file=sys.stderr,
        )
        return 2
    catalog = parse_catalog_ids(catalog_path)
    coverage, subsets = collect_coverage(repo_root)

    # Required-language sanity: a required language with no conformance directory
    # is a hard error, not a "0/N covered" warning. CI authors wiring --require
    # expect a missing directory to block the run.
    for lang in args.require:
        if lang not in coverage:
            rel_dir, _, _ = _SCRAPERS[lang]
            print(
                f"ERROR: --require {lang}: conformance directory not found at "
                f"{repo_root / rel_dir}",
                file=sys.stderr,
            )
            return 2
        # For subset languages, the manifest must also be present when --require is used.
        _, _, manifest_rel = _SCRAPERS[lang]
        if manifest_rel is not None and lang not in subsets:
            manifest_path = repo_root / manifest_rel
            print(
                f"ERROR: --require {lang}: subset manifest not found at {manifest_path}",
                file=sys.stderr,
            )
            return 2

    gaps = compute_gaps(catalog, coverage, subsets)
    print(render_report(catalog, coverage, gaps, subsets))

    required_gaps = {lang: missing for lang, missing in gaps.items() if lang in args.require}
    # A marker for an ID the catalog does not define claims coverage of nothing:
    # it is usually a renamed or retired ID whose real test lost its marker.
    required_strays = {lang: stray for lang in args.require if (stray := coverage[lang] - catalog)}
    if required_gaps:
        print(file=sys.stderr)
        print(
            f"FAIL: required languages have conformance gaps: {sorted(required_gaps)}",
            file=sys.stderr,
        )
    if required_strays:
        print(file=sys.stderr)
        for lang, stray in sorted(required_strays.items()):
            print(
                f"FAIL: {lang} tests reference IDs absent from the catalog: "
                + ", ".join(sorted(stray)),
                file=sys.stderr,
            )
    swift_name_mismatches = (
        find_swift_name_mismatches(repo_root / _SCRAPERS["swift"][0])
        if "swift" in args.require
        else []
    )
    if swift_name_mismatches:
        print(file=sys.stderr)
        print(
            "FAIL: Swift test names must contain each marked ID in title case:",
            file=sys.stderr,
        )
        for rel, ident, name in swift_name_mismatches:
            print(f"  {rel}: {ident} on {name}", file=sys.stderr)
    return 1 if required_gaps or required_strays or swift_name_mismatches else 0


if __name__ == "__main__":
    sys.exit(main())
