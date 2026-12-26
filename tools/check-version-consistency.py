#!/usr/bin/env python3
"""Cross-check manifest versions, compatibility matrix, and git tags.

Reads declared package versions from every flavor's manifest, parses the
compatibility matrix rows, lists git tags, and reports every mismatch.

Rules enforced:
  1. All flavor ``minSpecVersion`` fields must equal ``spec/VERSION``.
  2. Every version a manifest *claims* as shipped must have a matching
     git tag (e.g. ``csharp-v2.6.0``, ``python-v2.6.1``).
     ``spec/VERSION`` implies ``spec-v<version>``. Swift versions additionally
     imply the generic ``v<version>`` semantic tag required by SwiftPM.
  3. Every version a compatibility-matrix row *claims* must have a
     matching flavor tag (e.g. ``csharp-v2.5.0``). A row with a stable
     flavor release also implies ``spec-v<X.Y.0>``. Each Swift release also
     implies its generic ``v<version>`` semantic tag.
     Source-only rows containing only a pre-1.0 Rust flavor do not imply
     repository release tags.
  4. TypeScript and Rust example lockfiles must record the current local VMx
     package version so dependency refreshes cannot retain stale workspace
     metadata.
  5. Every current package version must have a non-empty bracketed CHANGELOG
     section before a release tag can publish an immutable artifact.
  6. The C# ``VMx.Notifications`` ``MinSpecVersion`` must be at least the highest
     spec version named on a ``### NOTIF-`` rule heading of ``spec/12-conformance.md``.

In-development exemption:
  ``spec/VERSION`` and versions recorded in its current matrix row are source
  history for the active line and may be untagged. Flavors version
  independently, so a package version may differ while its min-spec remains
  ``spec/VERSION``. Those tags are reported as "in development, untagged —
  OK" and do not cause a non-zero exit. All other ``major >= 2`` matrix rows
  and manifest versions require matching tags.

Exit codes:
    0  No mismatches detected.
    1  At least one mismatch found.
    2  A required source file is missing (spec/VERSION or
       compatibility-matrix.md).

Usage:
    uv --project langs/python run --locked --no-default-groups --group tools \
        python tools/check-version-consistency.py [--repo-root PATH]

Examples:
    # Default: discover repo root automatically, report, and exit 1 on issues.
    uv --project langs/python run --locked --no-default-groups --group tools \
        python tools/check-version-consistency.py

    # Explicit root (useful in CI when cwd differs):
    uv --project langs/python run --locked --no-default-groups --group tools \
        python tools/check-version-consistency.py --repo-root /workspace
"""

import argparse
import json
import re
import subprocess
import sys
from collections.abc import Iterable
from itertools import pairwise
from pathlib import Path

from markdown_it import MarkdownIt
from markdown_it.token import Token

# ─── enforcement policy ───────────────────────────────────────────────

# Only hard-fail (exit 1) for missing tags when the version's major
# component is at least this value.  Pre-2.0 releases (1.0.x, 1.1.x)
# pre-date consistent tagging; absent tags for those rows are printed
# as informational notes and do NOT cause exit 1.
MIN_ENFORCED_MAJOR: int = 2
FLAVORS: tuple[str, ...] = ("csharp", "python", "typescript", "swift", "rust")
TYPESCRIPT_EXAMPLE_LOCKS: tuple[Path, ...] = (
    Path("examples/typescript/console/hello-vmx/package-lock.json"),
    Path("examples/typescript/react/notes-showcase/package-lock.json"),
    Path("examples/typescript/integration-recipes/package-lock.json"),
)
REACT_EXAMPLE_LOCKS: tuple[Path, ...] = (
    Path("examples/typescript/react/notes-showcase/package-lock.json"),
)
RUST_EXAMPLE_LOCKS: tuple[Path, ...] = (
    Path("examples/rust/console/hello-vmx/Cargo.lock"),
    Path("examples/rust/tui/notes-showcase/Cargo.lock"),
    Path("benchmarks/rust/Cargo.lock"),
)
CSHARP_TAG_PREFIXES: dict[str, str] = {
    "VMx": "csharp",
    "VMx.Notifications": "csharp-notifications",
    "VMx.Extensions.DependencyInjection": "csharp-dependency-injection",
}
CSHARP_UNRELEASED_PACKAGES = (
    "VMx",
    "VMx.Notifications",
    "VMx.Extensions.DependencyInjection",
)
CSHARP_CHANGELOG_PACKAGES = CSHARP_UNRELEASED_PACKAGES[1:]

# ─── regexes ──────────────────────────────────────────────────────────

# Matches a canonical stable SemVer triple like 2.6.0 or 1.12.3.  ASCII-only
# components and the no-leading-zero rule keep visually similar or ambiguous
# claims out of release metadata.
_SEMVER_COMPONENT = r"(?:0|[1-9][0-9]*)"
_SEMVER_TRIPLE = rf"{_SEMVER_COMPONENT}\.{_SEMVER_COMPONENT}\.{_SEMVER_COMPONENT}"
_VERSION_RE = re.compile(rf"\b({_SEMVER_TRIPLE})\b", re.ASCII)
_STABLE_SEMVER_RE = re.compile(rf"^{_SEMVER_TRIPLE}$", re.ASCII)
_CHANGELOG_HEADING_RE = re.compile(r"^## \[([^\]]+)\](?:\([^)]*\))?(?:\s+.*)?$")
# The release-notes extractor (tools/extract-release-notes.awk)
# reads awk fields, so an adapter release heading must start in column 0, keep
# its optional link free of whitespace, and use only ASCII spaces or tabs.
_AWK_INVISIBLE_LINE_BREAKS = (
    "\r",
    "\x0b",
    "\x0c",
    "\x1c",
    "\x1d",
    "\x1e",
    "\x85",
    "\u2028",
    "\u2029",
)
# The raw-line test that tools/extract-release-notes.awk uses for a section
# boundary: "##" in column 0, then an ASCII awk [[:space:]] or the line end.
_EXTRACTOR_BOUNDARY_RE = re.compile(r"##(?:[ \t\v\f\r]|$)", re.ASCII)
_REACT_CHANGELOG_HEADING_RE = re.compile(
    r"^## \[([^\]\s]+)\](?:\([^)\s]*\))?(?:[ \t]+.*)?$", re.ASCII
)
# A dated version heading; CONTRIBUTING.md §4.3 requires its release tag.
_DATED_HEADING_RE = re.compile(r"^## \[([^\]]+)\](?: —| -) (\d{4}-\d{2}-\d{2})\s*$")
_DATED_HEADING_CHANGELOGS = (
    ("langs/csharp/CHANGELOG.md", "csharp", " — "),
    ("langs/python/CHANGELOG.md", "python", " — "),
    ("langs/typescript/CHANGELOG.md", "typescript", " — "),
    ("langs/swift/CHANGELOG.md", "swift", " — "),
    ("langs/rust/CHANGELOG.md", "rust", " — "),
    ("packages/react/CHANGELOG.md", "react", " - "),
    ("packages/vue/CHANGELOG.md", "vue", " - "),
)
# The npm adapters under packages/. Each has its own version, CHANGELOG and tag prefix.
_NPM_ADAPTERS = ("react", "vue")

_COMMONMARK = MarkdownIt("commonmark")

# Matches the spec column of a matrix row like "2.6.x" or "1.1.x".
_SPEC_ROW_RE = re.compile(
    rf"^({_SEMVER_COMPONENT}\.{_SEMVER_COMPONENT})\.x$",
    re.ASCII,
)
# The C# companion whose MinSpecVersion must cover the newest NOTIF- rule.
_NOTIF_COMPANION = "csharp/VMx.Notifications"
# A "### NOTIF-NNN ... — spec vX.Y[.Z]" rule heading; group 1 is the spec version.
_NOTIF_RULE_SPEC_RE = re.compile(r"### NOTIF-\d+ .* — spec v(\d+\.\d+(?:\.\d+)?)", re.ASCII)


# ─── helpers ──────────────────────────────────────────────────────────


def _tag_major(tag: str) -> int:
    """Return the major version component embedded in a tag name.

    Handles patterns like ``csharp-v2.6.0``, ``spec-v1.0.0``, ``v2.4.0``.
    Returns the minimum enforced major for tags whose version cannot be parsed,
    so unknown tag shapes fail closed.
    """
    m = re.search(rf"[vV]({_SEMVER_COMPONENT})\.{_SEMVER_COMPONENT}\.{_SEMVER_COMPONENT}", tag)
    return int(m.group(1)) if m else MIN_ENFORCED_MAJOR


def partition_missing_tags(
    missing: dict[str, list[str]],
) -> tuple[dict[str, list[str]], dict[str, list[str]]]:
    """Separate enforced claims from informational historical matrix gaps."""
    enforced = {
        tag: reasons
        for tag, reasons in missing.items()
        if _tag_major(tag) >= MIN_ENFORCED_MAJOR
        or any("manifest version=" in reason for reason in reasons)
    }
    informational = {tag: reasons for tag, reasons in missing.items() if tag not in enforced}
    return enforced, informational


def _tag_version(tag: str) -> str:
    """Return the ``X.Y.Z`` semver embedded in a tag name, or ``""`` if absent.

    Handles patterns like ``csharp-v3.0.0``, ``spec-v3.0.0``, ``v3.0.0``.
    Used to identify tags for the current (in-development) version, which is
    exempt from the tag requirement until it is tagged at release.
    """
    m = re.search(rf"[vV]({_SEMVER_TRIPLE})", tag)
    return m.group(1) if m else ""


# ─── manifest parsers ─────────────────────────────────────────────────


def parse_spec_version(repo_root: Path) -> str:
    """Return the trimmed version string from ``spec/VERSION``."""
    return (repo_root / "spec" / "VERSION").read_text(encoding="utf-8").strip()


def parse_csharp_versions(csproj_path: Path) -> dict[str, str]:
    """Extract package version metadata from a ``.csproj`` file."""
    text = csproj_path.read_text(encoding="utf-8")
    ver_m = re.search(r"<Version>([^<]+)</Version>", text)
    msv_m = re.search(r"<MinSpecVersion>([^<]+)</MinSpecVersion>", text)
    pkg_m = re.search(r"<PackageId>([^<]+)</PackageId>", text)
    unreleased_m = re.search(r"<IsUnreleased>([^<]+)</IsUnreleased>", text)
    package_id = pkg_m.group(1).strip() if pkg_m else csproj_path.stem
    if package_id not in CSHARP_TAG_PREFIXES:
        raise ValueError(f"C# package {package_id!r} has no collision-free release tag namespace")
    return {
        "package_id": package_id,
        "version": ver_m.group(1).strip() if ver_m else "",
        "min_spec_version": msv_m.group(1).strip() if msv_m else "",
        "tag_prefix": CSHARP_TAG_PREFIXES[package_id],
        "require_current_spec": "true" if csproj_path.stem == "VMx" else "false",
        "unreleased": (
            "true" if unreleased_m and unreleased_m.group(1).strip().lower() == "true" else "false"
        ),
    }


def parse_python_versions(about_path: Path) -> dict[str, str]:
    """Extract ``__version__`` and ``__min_spec_version__`` from ``__about__.py``."""
    text = about_path.read_text(encoding="utf-8")
    ver_m = re.search(r'__version__\s*=\s*["\']([^"\']+)["\']', text)
    msv_m = re.search(r'__min_spec_version__\s*=\s*["\']([^"\']+)["\']', text)
    return {
        "version": ver_m.group(1) if ver_m else "",
        "min_spec_version": msv_m.group(1) if msv_m else "",
    }


def parse_typescript_versions(pkg_path: Path, src_dir: Path) -> dict[str, str]:
    """Extract ``version`` from ``package.json`` and ``__minSpecVersion__`` from src."""
    pkg = json.loads(pkg_path.read_text(encoding="utf-8"))
    version = pkg.get("version", "")
    min_spec = ""
    _msv_re = re.compile(r'__minSpecVersion__\s*=\s*["\']([^"\']+)["\']')
    for ts_file in sorted(src_dir.rglob("*.ts")):
        m = _msv_re.search(ts_file.read_text(encoding="utf-8"))
        if m:
            min_spec = m.group(1)
            break
    return {"version": version, "min_spec_version": min_spec}


def check_typescript_example_locks(repo_root: Path, expected_version: str) -> list[str]:
    """Report stale local VMx metadata in tracked TypeScript example lockfiles."""
    return _check_local_npm_package_locks(
        repo_root, TYPESCRIPT_EXAMPLE_LOCKS, "@thekaveh/vmx", expected_version
    )


def check_react_example_locks(repo_root: Path, expected_version: str) -> list[str]:
    """Report stale local React adapter metadata in tracked example lockfiles."""
    return _check_local_npm_package_locks(
        repo_root, REACT_EXAMPLE_LOCKS, "@thekaveh/vmx-react", expected_version
    )


def _check_local_npm_package_locks(
    repo_root: Path, locks: tuple[Path, ...], package_name: str, expected_version: str
) -> list[str]:
    issues: list[str] = []
    for relative_path in locks:
        lock_path = repo_root / relative_path
        if not lock_path.is_file():
            continue
        lock_data = json.loads(lock_path.read_text(encoding="utf-8"))
        packages = lock_data.get("packages", {})
        local_entries = [
            package
            for package_key, package in packages.items()
            if isinstance(package, dict)
            and (
                package.get("name") == package_name or package_key == f"node_modules/{package_name}"
            )
        ]
        if not local_entries:
            issues.append(f"  {relative_path}: local {package_name} package metadata is missing")
            continue
        actual_version = local_entries[0].get("version", "")
        if actual_version != expected_version:
            issues.append(
                f"  {relative_path}: local {package_name} version {actual_version!r} "
                f"!= manifest version {expected_version!r}"
            )
    return issues


def check_rust_example_locks(repo_root: Path, expected_version: str) -> list[str]:
    """Report stale local ``vmx-rs`` metadata in tracked Rust example locks."""
    issues: list[str] = []
    for relative_path in RUST_EXAMPLE_LOCKS:
        lock_path = repo_root / relative_path
        if not lock_path.is_file():
            continue
        package_blocks = re.findall(
            r"(?ms)^\[\[package\]\]\s*\n(.*?)(?=^\[\[package\]\]|\Z)",
            lock_path.read_text(encoding="utf-8"),
        )
        local_blocks = [
            block
            for block in package_blocks
            if re.search(r'^name = "vmx-rs"$', block, re.MULTILINE)
        ]
        if not local_blocks:
            issues.append(f"  {relative_path}: local vmx-rs package metadata is missing")
            continue
        version_match = re.search(r'^version = "([^"]*)"$', local_blocks[0], re.MULTILINE)
        actual_version = version_match.group(1) if version_match else ""
        if actual_version != expected_version:
            issues.append(
                f"  {relative_path}: local vmx-rs version {actual_version!r} "
                f"!= manifest version {expected_version!r}"
            )
    return issues


def _inline_visible_text(token: Token) -> str:
    """Return the rendered text of an inline CommonMark token."""
    return "".join(
        " "
        if child.type in {"softbreak", "hardbreak"}
        else child.content
        if child.type in {"text", "code_inline", "image"}
        else ""
        for child in token.children or ()
    ).strip()


def _top_level_headings(lines: list[str], level: int) -> list[tuple[int, int, str]]:
    """Return source spans and visible text for top-level CommonMark headings."""
    source = "\n".join(lines)
    if lines:
        source += "\n"
    tokens = _COMMONMARK.parse(source)
    headings: list[tuple[int, int, str]] = []
    for index, token in enumerate(tokens):
        if (
            token.type != "heading_open"
            or token.tag != f"h{level}"
            or token.level != 0
            or token.map is None
        ):
            continue
        inline = tokens[index + 1]
        headings.append((token.map[0], token.map[1], _inline_visible_text(inline)))
    return headings


def _has_substantive_markdown(lines: list[str]) -> bool:
    """Return whether lines contain content beyond top-level headings."""
    source = "\n".join(lines)
    if lines:
        source += "\n"
    heading_lines = {
        line
        for token in _COMMONMARK.parse(source)
        if token.type == "heading_open" and token.level == 0 and token.map is not None
        for line in range(*token.map)
    }
    return any(line.strip() and index not in heading_lines for index, line in enumerate(lines))


def _parse_changelog_sections(
    changelog: Path, packages: tuple[str, ...] = ()
) -> tuple[dict[str, list[str]], list[str]]:
    """Parse canonical bracketed H2 sections, rejecting ambiguous keys.

    Without C# ``packages``, the CHANGELOG feeds tools/extract-release-notes.awk,
    which ends a section at every raw column-0 ``##`` line. A column-0 ``##``
    line that CommonMark does not read as a heading (inside a fenced code block
    or an HTML block) is then rejected, so the parser and the extractor agree on
    the section boundaries (#1381). The C# release renders its notes from
    CommonMark tokens, so its CHANGELOG keeps such lines.
    """
    lines = changelog.read_text(encoding="utf-8").splitlines()
    starts: list[tuple[str, int]] = []
    seen: set[str] = set()
    issues: list[str] = []
    headings = _top_level_headings(lines, 2)
    if not packages:
        heading_starts = {index for index, _, _ in headings}
        issues.extend(
            f"  {changelog}: line {index + 1} {line!r} starts with '##' but is not a "
            "CHANGELOG heading (it is inside a code block or HTML block); the "
            "release-notes extractor would end the section there"
            for index, line in enumerate(lines)
            if _EXTRACTOR_BOUNDARY_RE.match(line) and index not in heading_starts
        )
    for index, end, _ in headings:
        line = lines[index]
        heading_line = line.lstrip(" ")
        if end != index + 1 or not heading_line.startswith("## ["):
            issues.append(f"  {changelog}: noncanonical bracketed CHANGELOG H2 {line!r}")
            continue
        match = _CHANGELOG_HEADING_RE.fullmatch(heading_line)
        if match is None:
            issues.append(f"  {changelog}: malformed bracketed CHANGELOG section heading {line!r}")
            continue
        key = match.group(1)
        package_version = any(
            key.startswith(f"{package} ")
            and _STABLE_SEMVER_RE.fullmatch(key.removeprefix(f"{package} "))
            for package in packages
        )
        if key != "Unreleased" and not _STABLE_SEMVER_RE.fullmatch(key) and not package_version:
            issues.append(f"  {changelog}: invalid bracketed CHANGELOG section key {key!r}")
            continue
        if key in seen:
            if key == "Unreleased":
                issues.append(f"  {changelog}: expected exactly one [Unreleased] section")
            else:
                issues.append(f"  {changelog}: duplicate bracketed CHANGELOG section key {key!r}")
            continue
        seen.add(key)
        starts.append((key, index))
    if issues:
        return {}, issues
    if starts and starts[0][0] != "Unreleased":
        return (
            {},
            [f"  {changelog}: [Unreleased] must be the first bracketed CHANGELOG section"],
        )
    sections = {
        key: lines[
            start + 1 : starts[position + 1][1] if position + 1 < len(starts) else len(lines)
        ]
        for position, (key, start) in enumerate(starts)
    }
    return sections, []


def _check_changelog_version_order(
    changelog: Path,
    sections: dict[str, list[str]],
    expected_versions: dict[str, str],
    core_label: str = "core",
) -> list[str]:
    """Require each package namespace to start current and descend strictly."""
    versions: dict[str, list[str]] = {}
    for key in sections:
        if key == "Unreleased":
            continue
        if _STABLE_SEMVER_RE.fullmatch(key):
            namespace, version = "", key
        else:
            namespace = next(
                package for package in CSHARP_CHANGELOG_PACKAGES if key.startswith(f"{package} ")
            )
            version = key.removeprefix(f"{namespace} ")
        versions.setdefault(namespace, []).append(version)

    for namespace, expected in expected_versions.items():
        history = versions.get(namespace, [])
        if not history:
            continue
        label = namespace or core_label
        if history[0] != expected:
            return [
                f"  {changelog}: first {label} version {history[0]!r} "
                f"!= manifest version {expected!r}"
            ]
        for previous, current in pairwise(history):
            previous_key = tuple(int(part) for part in previous.split("."))
            current_key = tuple(int(part) for part in current.split("."))
            if previous_key <= current_key:
                return [
                    f"  {changelog}: {label} CHANGELOG versions are not strictly "
                    f"descending at {previous!r}, {current!r}"
                ]
    return []


def check_changelog_sections(repo_root: Path, manifests: dict[str, dict[str, str]]) -> list[str]:
    """Report missing or empty current-version CHANGELOG sections."""
    issues: list[str] = []
    parsed: dict[Path, tuple[dict[str, list[str]], list[str]]] = {}
    reported_parse_errors: set[Path] = set()
    expected_by_changelog: dict[Path, dict[str, str]] = {}
    for flavor, info in manifests.items():
        version = info.get("version", "")
        if not version:
            continue
        family = flavor.split("/", 1)[0]
        changelog = repo_root / "langs" / family / "CHANGELOG.md"
        namespace = info.get("package_id", "") if "/" in flavor else ""
        expected_by_changelog.setdefault(changelog, {})[namespace] = version
    order_errors: dict[Path, list[str]] = {}
    for flavor, info in sorted(manifests.items()):
        version = info.get("version", "")
        if not version:
            continue
        family = flavor.split("/", 1)[0]
        changelog = repo_root / "langs" / family / "CHANGELOG.md"
        if not changelog.is_file():
            issues.append(f"  {flavor}: missing {changelog.relative_to(repo_root)}")
            continue
        package_id = info.get("package_id", "")
        heading = f"{package_id} {version}" if "/" in flavor else version
        sections, parse_errors = parsed.setdefault(
            changelog,
            _parse_changelog_sections(
                changelog,
                CSHARP_CHANGELOG_PACKAGES if family == "csharp" else (),
            ),
        )
        if parse_errors:
            if changelog not in reported_parse_errors:
                issues.extend(parse_errors)
                reported_parse_errors.add(changelog)
            continue
        changelog_order_errors = order_errors.setdefault(
            changelog,
            _check_changelog_version_order(changelog, sections, expected_by_changelog[changelog]),
        )
        if changelog_order_errors:
            if changelog not in reported_parse_errors:
                issues.extend(changelog_order_errors)
                reported_parse_errors.add(changelog)
            continue
        if heading not in sections:
            issues.append(
                f"  {flavor}: CHANGELOG section {heading!r} is missing for current version"
            )
            continue
        substantive = _has_substantive_markdown(sections[heading])
        if not substantive:
            issues.append(
                f"  {flavor}: CHANGELOG section {heading!r} has no substantive release notes"
            )
    return issues


def _adapter_versions(repo_root: Path) -> dict[str, str]:
    """Return the package.json version of each npm adapter under ``packages/``."""
    versions: dict[str, str] = {}
    for adapter in _NPM_ADAPTERS:
        manifest = repo_root / "packages" / adapter / "package.json"
        if manifest.is_file():
            version = str(json.loads(manifest.read_text(encoding="utf-8")).get("version", ""))
            if version:
                versions[adapter] = version
    return versions


def check_react_changelog_section(repo_root: Path, adapter: str = "react") -> list[str]:
    """Require a substantive section for an npm adapter's current version.

    ``adapter`` names the directory under ``packages/``: ``react`` or ``vue``.

    The versioned sections must also start at the package.json version and
    descend strictly, as check_changelog_sections requires of each flavor.

    An adapter is versioned independently of the core TypeScript package and
    is not part of the flavor manifests, so it gets its own check: a release
    tag must never publish a version whose notes are missing.
    """
    package_json = repo_root / "packages" / adapter / "package.json"
    if not package_json.is_file():
        return []
    version = str(json.loads(package_json.read_text(encoding="utf-8")).get("version", ""))
    if not version:
        return [f"  {adapter}: packages/{adapter}/package.json has no version"]
    if not _STABLE_SEMVER_RE.fullmatch(version):
        # A key such as "Unreleased" would otherwise match a CHANGELOG section (#1401).
        return [
            f"  {adapter}: packages/{adapter}/package.json version={version!r} "
            "is not exact stable SemVer (X.Y.Z)"
        ]
    changelog = repo_root / "packages" / adapter / "CHANGELOG.md"
    if not changelog.is_file():
        return [f"  {adapter}: missing {changelog.relative_to(repo_root)}"]
    sections, parse_errors = _parse_changelog_sections(changelog, ())
    if parse_errors:
        return parse_errors
    text = changelog.read_bytes().decode("utf-8")
    if any(separator in text for separator in _AWK_INVISIBLE_LINE_BREAKS):
        # Python splits lines on these, awk does not, so the two would disagree.
        return [f"  {adapter}: CHANGELOG contains a line break other than \\n"]
    lines = text.splitlines()
    extractable = [
        f"  {adapter}: CHANGELOG heading {lines[index]!r} is not in a form the release-notes "
        "extractor reads (column 0, a link without spaces, ASCII spacing)"
        for index, _, _ in _top_level_headings(lines, 2)
        if not _REACT_CHANGELOG_HEADING_RE.fullmatch(lines[index])
    ]
    if extractable:
        return extractable
    if version not in sections:
        return [f"  {adapter}: CHANGELOG section {version!r} is missing for current version"]
    # The same order rule as the flavor CHANGELOGs (#786).
    order = _check_changelog_version_order(changelog, sections, {"": version}, adapter)
    if order:
        return order
    if not _has_substantive_markdown(sections[version]):
        return [f"  {adapter}: CHANGELOG section {version!r} has no substantive release notes"]
    return []


def _unreleased_notes(changelog: Path, package: str = "") -> tuple[list[str], bool]:
    """Return parse issues and whether [Unreleased] (or its package part) has notes."""
    sections, parse_errors = _parse_changelog_sections(
        changelog, CSHARP_CHANGELOG_PACKAGES if package else ()
    )
    if parse_errors:
        return parse_errors, False
    if "Unreleased" not in sections:
        return [f"  {changelog}: missing [Unreleased] section"], False
    unreleased = sections["Unreleased"]
    if package:
        headings = _top_level_headings(unreleased, 3)
        package_starts = [(start, end) for start, end, text in headings if text == package]
        if not package_starts:
            return [f"  {changelog}: [Unreleased] missing {package} package section"], False
        if len(package_starts) != 1:
            return [
                f"  {changelog}: [Unreleased] expected exactly one {package} package section"
            ], False
        package_start, package_body_start = package_starts[0]
        package_end = next(
            (start for start, _, _ in headings if start > package_start),
            len(unreleased),
        )
        unreleased = unreleased[package_body_start:package_end]
    return [], _has_substantive_markdown(unreleased)


def check_release_unreleased(changelog: Path, package: str = "") -> list[str]:
    """Reject substantive notes left outside the immutable tagged section."""
    issues, substantive = _unreleased_notes(changelog, package)
    if issues:
        return issues
    if substantive:
        scope = f" {package}" if package else ""
        return [f"  {changelog}: [Unreleased]{scope} contains substantive notes at tag publication"]
    return []


_BREAKING_ENTRY_RE = re.compile(r"^\s*[-*]\s+\*\*BREAKING(?:\s*\([^)]*\))?:\*\*")


def check_release_breaking_major(changelog: Path, release_tag: str, tags: set[str]) -> list[str]:
    """Require a new major version for a Python release that ships a break.

    The release ships every CHANGELOG section newer than the previous
    ``python-v`` tag, up to its own version. When one of those sections holds a
    ``**BREAKING:**`` entry, README §6.1 and ADR-0231 require a major bump, so
    the release must not keep the previous tag's major version.
    """
    release = _tag_version(release_tag)
    if not release:
        return []
    earlier = [
        version
        for version in (_tag_version(tag) for tag in tags if tag.startswith("python-v"))
        if version and _version_tuple(version) < _version_tuple(release)
    ]
    if not earlier:
        return []
    previous = max(earlier, key=_version_tuple)
    if _version_tuple(release)[0] > _version_tuple(previous)[0]:
        return []
    sections, issues = _parse_changelog_sections(changelog)
    if issues:
        return issues
    breaking = sorted(
        (
            key
            for key, lines in sections.items()
            if key != "Unreleased"
            and _version_tuple(previous) < _version_tuple(key) <= _version_tuple(release)
            and any(_BREAKING_ENTRY_RE.match(line) for line in lines)
        ),
        key=_version_tuple,
    )
    if not breaking:
        return []
    return [
        f"  {changelog}: python-v{release} keeps the major version of python-v{previous}, "
        f"but its notes hold **BREAKING:** entries in [{'], ['.join(breaking)}]; "
        "README §6.1 and ADR-0231 require a major version"
    ]


def check_unreleased_source_placement(
    repo_root: Path, manifests: dict[str, dict[str, str]]
) -> list[str]:
    """Keep [Unreleased] empty while the current source version is unreleased.

    CONTRIBUTING.md §4.3 records a change in the section of the package's
    current source version. While that section is headed
    ``unreleased source version``, the package's [Unreleased] notes (its
    ``### <package>`` subsection in C#) must stay empty (#1337). Each npm
    adapter changelog, versioned by its own ``package.json``, follows the same
    rule.
    """
    targets: list[tuple[str, Path, str, str]] = []
    for flavor, info in sorted(manifests.items()):
        version = info.get("version", "")
        if not version:
            continue
        family = flavor.split("/", 1)[0]
        package = info.get("package_id", "") if family == "csharp" else ""
        heading = version if package in ("", "VMx") else f"{package} {version}"
        targets.append((flavor, repo_root / "langs" / family / "CHANGELOG.md", heading, package))
    for adapter, version in _adapter_versions(repo_root).items():
        targets.append((adapter, repo_root / "packages" / adapter / "CHANGELOG.md", version, ""))

    issues: list[str] = []
    for label, changelog, heading, package in targets:
        if not changelog.is_file():
            continue
        current = [
            line
            for line in changelog.read_text(encoding="utf-8").splitlines()
            if (match := _CHANGELOG_HEADING_RE.fullmatch(line)) and match.group(1) == heading
        ]
        if not current or not current[0].rstrip().endswith("unreleased source version"):
            continue
        parse_issues, substantive = _unreleased_notes(changelog, package)
        if parse_issues:
            continue  # The changelog section checks already report parse errors.
        if substantive:
            scope = f" {package}" if package else ""
            issues.append(
                f"  {label}: [Unreleased]{scope} has notes, but [{heading}] is an unreleased "
                "source version; record them in that section"
            )
    return issues


def check_dated_changelog_headings(
    repo_root: Path, manifests: dict[str, dict[str, str]], tags: set[str]
) -> list[str]:
    """Report a dated CHANGELOG heading whose release tag does not exist.

    CONTRIBUTING.md §4.3: a heading date is the tag date. A version that was
    never tagged keeps its date as ``source version of YYYY-MM-DD, not
    tagged``. Each package's current version is exempt between its
    release-prep PR and its tag.
    """
    current = {
        f"{info['tag_prefix']}-v{info['version']}"
        for info in manifests.values()
        if info.get("tag_prefix") and info.get("version")
    }
    current.update(
        f"{adapter}-v{version}" for adapter, version in _adapter_versions(repo_root).items()
    )

    issues: list[str] = []
    for relative, prefix, separator in _DATED_HEADING_CHANGELOGS:
        changelog = repo_root / relative
        if not changelog.is_file():
            continue
        lines = changelog.read_text(encoding="utf-8").splitlines()
        for number, line in enumerate(lines, start=1):
            match = _DATED_HEADING_RE.fullmatch(line)
            if not match:
                continue
            key, date = match.groups()
            package, _, version = key.rpartition(" ")
            tag_prefix = CSHARP_TAG_PREFIXES.get(package) if package else prefix
            if tag_prefix is None:
                continue  # Not a package key; the section checks report it.
            tag = f"{tag_prefix}-v{version}"
            if tag in tags or tag in current:
                continue
            issues.append(
                f"  {relative}:{number}: [{key}] is dated {date}, but tag {tag} does not "
                f"exist; write '## [{key}]{separator}source version of {date}, not tagged'"
            )
    return issues


def check_csharp_unreleased_structure(changelog: Path) -> list[str]:
    """Require a fail-closed package partition for independent C# releases."""
    sections, parse_errors = _parse_changelog_sections(changelog, CSHARP_CHANGELOG_PACKAGES)
    if parse_errors:
        return parse_errors
    if "Unreleased" not in sections:
        return [f"  {changelog}: missing [Unreleased] section"]
    unreleased = sections["Unreleased"]
    headings = _top_level_headings(unreleased, 3)
    if [text for _, _, text in headings] != list(CSHARP_UNRELEASED_PACKAGES):
        expected = ", ".join(CSHARP_UNRELEASED_PACKAGES)
        return [
            f"  {changelog}: [Unreleased] C# package sections must appear exactly "
            f"once in {expected} order"
        ]
    first_heading = headings[0][0]
    if any(line.strip() for line in unreleased[:first_heading]):
        return [f"  {changelog}: [Unreleased] contains notes outside a C# package section"]
    return []


def release_flavor(tag: str) -> str:
    """Map one supported immutable release tag to its flavor directory."""
    if tag.startswith("csharp-"):
        return "csharp"
    for flavor in ("python", "typescript", "react", "vue", "rust", "swift"):
        if tag.startswith(f"{flavor}-v"):
            return flavor
    return ""


def csharp_release_package(tag: str) -> str:
    """Map one C# release tag to its independently versioned package."""
    if tag.startswith("csharp-notifications-v"):
        return "VMx.Notifications"
    if tag.startswith("csharp-dependency-injection-v"):
        return "VMx.Extensions.DependencyInjection"
    if tag.startswith("csharp-v"):
        return "VMx"
    return ""


def parse_swift_versions(version_swift_path: Path) -> dict[str, str]:
    """Extract ``current`` and ``minSpecVersion`` from ``VMx/Version.swift``."""
    text = version_swift_path.read_text(encoding="utf-8")
    cur_m = re.search(r"static\s+let\s+current\s*=\s*[\"']([^\"']+)[\"']", text)
    msv_m = re.search(r"static\s+let\s+minSpecVersion\s*=\s*[\"']([^\"']+)[\"']", text)
    return {
        "version": cur_m.group(1) if cur_m else "",
        "min_spec_version": msv_m.group(1) if msv_m else "",
    }


def parse_rust_versions(cargo_toml_path: Path, lib_rs_path: Path) -> dict[str, str]:
    """Extract ``version`` from Cargo.toml and ``MIN_SPEC_VERSION`` from lib.rs."""
    cargo_text = cargo_toml_path.read_text(encoding="utf-8")
    lib_text = lib_rs_path.read_text(encoding="utf-8")
    ver_m = re.search(r'(?m)^version\s*=\s*"([^"]+)"', cargo_text)
    msv_m = re.search(r'(?m)^pub\s+const\s+MIN_SPEC_VERSION:\s*&str\s*=\s*"([^"]+)"', lib_text)
    return {
        "version": ver_m.group(1) if ver_m else "",
        "min_spec_version": msv_m.group(1) if msv_m else "",
    }


def collect_manifests(repo_root: Path) -> dict[str, dict[str, str]]:
    """Collect version info from every flavor manifest that is present."""
    manifests: dict[str, dict[str, str]] = {}

    csharp_src = repo_root / "langs" / "csharp" / "src"
    if csharp_src.is_dir():
        for csproj in sorted(csharp_src.glob("*/*.csproj")):
            info = parse_csharp_versions(csproj)
            package_id = info.get("package_id") or csproj.stem
            key = "csharp" if package_id == "VMx" else f"csharp/{package_id}"
            manifests[key] = info

    about = repo_root / "langs" / "python" / "src" / "vmx" / "__about__.py"
    if about.is_file():
        manifests["python"] = {
            **parse_python_versions(about),
            "tag_prefix": "python",
            "require_current_spec": "true",
        }

    pkg = repo_root / "langs" / "typescript" / "package.json"
    ts_src = repo_root / "langs" / "typescript" / "src"
    if pkg.is_file():
        manifests["typescript"] = {
            **parse_typescript_versions(pkg, ts_src),
            "tag_prefix": "typescript",
            "require_current_spec": "true",
        }

    swift_ver = repo_root / "langs" / "swift" / "Sources" / "VMx" / "Version.swift"
    if swift_ver.is_file():
        manifests["swift"] = {
            **parse_swift_versions(swift_ver),
            "tag_prefix": "swift",
            "require_current_spec": "true",
        }

    rust_cargo = repo_root / "langs" / "rust" / "Cargo.toml"
    rust_lib = repo_root / "langs" / "rust" / "src" / "lib.rs"
    if rust_cargo.is_file() and rust_lib.is_file():
        manifests["rust"] = {
            **parse_rust_versions(rust_cargo, rust_lib),
            "tag_prefix": "rust",
            "require_current_spec": "true",
        }

    return manifests


# ─── matrix parser ────────────────────────────────────────────────────


def _strip_html_comments(value: str) -> str:
    """Remove complete HTML comments, including comments spanning newlines."""
    while (start := value.find("<!--")) != -1:
        end = value.find("-->", start + 4)
        if end == -1:
            return value[:start]
        value = value[:start] + value[end + 3 :]
    return value


def _versions(row: dict[str, object], key: str) -> list[str]:
    """Return the versions in one cell of a parsed matrix row; a missing cell is empty."""
    value = row.get(key, [])
    if not isinstance(value, list):
        raise TypeError(f"compatibility-matrix.md cell {key!r} is not a list: {value!r}")
    return [str(version) for version in value]


def parse_matrix(matrix_path: Path) -> list[dict[str, object]]:
    """Parse the main table from ``compatibility-matrix.md``.

    Returns a list of row dicts::

        [
            {
                "spec_row": "2.6.x",
                "csharp": ["2.6.0"],
                "python": ["2.6.1"],
                "typescript": ["2.6.0"],
                "swift": ["2.6.0"],
            },
            ...
        ]

    Cells containing ``—`` (em-dash) or ``-`` map to an empty list.
    Annotation parentheticals like ``(subset)`` are stripped before
    version extraction.  Range cells (e.g. ``1.1.0`` to ``1.2.0``) yield
    ``["1.1.0", "1.2.0"]``.  A spec-cell
    ``[^legacy-semantic-tag-only]`` marker records the historical case where
    the immutable semantic ``vX.Y.0`` tag exists without a duplicate
    ``spec-vX.Y.0`` operational tag. ``[^source-only]`` records an
    implementation line that was never published or tagged.
    """
    lines = matrix_path.read_text(encoding="utf-8").splitlines()
    header_candidates: list[tuple[int, list[str]]] = []

    # Locate the header row (contains "spec" and "csharp").
    for i, line in enumerate(lines):
        stripped = line.strip()
        if not stripped.startswith("|"):
            continue
        cells = [c.strip() for c in stripped.strip("|").split("|")]
        if len(cells) >= 5 and cells[0].strip().lower() == "spec":
            header_candidates.append((i, [cell.lower() for cell in cells]))

    if len(header_candidates) != 1:
        raise ValueError(
            "compatibility matrix must contain exactly one table headed by a spec column"
        )
    header_idx, header_cells = header_candidates[0]
    if len(header_cells) != len(set(header_cells)):
        raise ValueError("compatibility matrix header contains duplicate columns")
    required_columns = {"spec", *FLAVORS}
    if set(header_cells) != required_columns:
        missing = sorted(required_columns - set(header_cells))
        extra = sorted(set(header_cells) - required_columns)
        raise ValueError(f"compatibility matrix header mismatch: missing={missing}, extra={extra}")

    if header_idx + 1 >= len(lines):
        raise ValueError("compatibility matrix table has no separator row")
    separator_cells = [cell.strip() for cell in lines[header_idx + 1].strip().strip("|").split("|")]
    if len(separator_cells) != len(header_cells) or any(
        re.fullmatch(r":?-{3,}:?", cell) is None for cell in separator_cells
    ):
        raise ValueError("compatibility matrix table has an invalid separator row")

    rows: list[dict[str, object]] = []
    seen_spec_rows: set[str] = set()
    # Skip the header (+0) and separator (+1); data starts at +2.
    for line in lines[header_idx + 2 :]:
        stripped = line.strip()
        if not stripped.startswith("|"):
            break
        cells = [c.strip() for c in stripped.strip("|").split("|")]
        if len(cells) != len(header_cells):
            raise ValueError(f"compatibility matrix row has the wrong column count: {stripped!r}")
        spec_cell = cells[0].strip()
        legacy_semantic_tag_only = "[^legacy-semantic-tag-only]" in spec_cell
        source_only = "[^source-only]" in spec_cell
        spec_row = re.sub(r"\[\^[^]]+\]", "", _strip_html_comments(spec_cell)).strip()
        if not _SPEC_ROW_RE.fullmatch(spec_row):
            raise ValueError(f"compatibility matrix spec claim {spec_cell!r} is not exact X.Y.x")
        if spec_row in seen_spec_rows:
            raise ValueError(f"compatibility matrix spec row {spec_row!r} is duplicated")
        seen_spec_rows.add(spec_row)

        row: dict[str, object] = {"spec_row": spec_row}
        if legacy_semantic_tag_only:
            row["legacy_semantic_tag_only"] = True
        if source_only:
            row["source_only"] = True
        for flavor in FLAVORS:
            try:
                idx = header_cells.index(flavor)
            except ValueError:
                row[flavor] = []
                continue
            cell = cells[idx].strip() if idx < len(cells) else ""
            # Strip documented annotations while validating the entire remaining
            # version claim rather than accepting a SemVer-looking substring.
            cell = re.sub(r"\[\^[^]]+\]|\s*\([^)]*\)", "", _strip_html_comments(cell)).strip()
            if cell in ("—", "-", ""):
                row[flavor] = []
            else:
                versions = re.split(r"\s*(?:\u2013|\u2014|\bto\b)\s*", cell)
                if len(versions) not in (1, 2) or any(
                    not _STABLE_SEMVER_RE.fullmatch(version) for version in versions
                ):
                    raise ValueError(
                        "compatibility matrix "
                        f"{spec_row} {flavor} claim {cells[idx].strip()!r} "
                        "is not exact stable SemVer or a two-version range"
                    )
                row[flavor] = versions
        rows.append(row)

    if not rows:
        raise ValueError("compatibility matrix table contains no version rows")
    return rows


# ─── git tags ─────────────────────────────────────────────────────────


def get_git_tags(repo_root: Path) -> set[str]:
    """Return the full set of git tags visible from ``repo_root``."""
    result = subprocess.run(
        ["git", "tag", "--list"],
        capture_output=True,
        text=True,
        cwd=str(repo_root),
        check=True,
        timeout=10,
    )
    return {line for line in result.stdout.splitlines() if line.strip()}


# ─── consistency checks ───────────────────────────────────────────────


def check_min_spec_versions(
    spec_version: str,
    manifests: dict[str, dict[str, str]],
) -> list[str]:
    """Return one issue string per flavor whose ``minSpecVersion`` != ``spec/VERSION``."""
    issues: list[str] = []
    for flavor, info in sorted(manifests.items()):
        if info.get("require_current_spec", "true") == "false":
            continue
        msv = info.get("min_spec_version", "")
        if msv != spec_version:
            issues.append(f"  {flavor}: minSpecVersion={msv!r} but spec/VERSION={spec_version!r}")
    return issues


def _version_tuple(version: str) -> tuple[int, int, int]:
    """Return ``(major, minor, patch)`` for an ``X.Y`` or ``X.Y.Z`` string; patch defaults to 0."""
    major, minor, *patch = (int(part) for part in version.split("."))
    return (major, minor, patch[0] if patch else 0)


def check_notifications_min_spec(
    repo_root: Path,
    manifests: dict[str, dict[str, str]],
) -> list[str]:
    """Report a notifications companion whose ``MinSpecVersion`` lags its newest NOTIF rule.

    The companion implements every ``NOTIF-NNN`` rule of ``spec/12-conformance.md``, so its
    declared minimum spec must be at least the highest ``spec vX.Y[.Z]`` suffix on a
    ``### NOTIF-`` heading. The companion skips the ``spec/VERSION`` equality rule, so
    nothing else compares this value with the catalog. A missing catalog or companion yields
    no issue, and so does a value that is not exact ``X.Y.Z`` (``validate_semver_values``
    reports that form).
    """
    manifest = manifests.get(_NOTIF_COMPANION)
    catalog = repo_root / "spec" / "12-conformance.md"
    if manifest is None or not catalog.is_file():
        return []
    rule_specs = [
        _version_tuple(match.group(1))
        for line in catalog.read_text(encoding="utf-8").splitlines()
        if (match := _NOTIF_RULE_SPEC_RE.fullmatch(line))
    ]
    declared = manifest.get("min_spec_version", "")
    if not rule_specs or not _STABLE_SEMVER_RE.fullmatch(declared):
        return []
    newest = max(rule_specs)
    if _version_tuple(declared) >= newest:
        return []
    newest_text = ".".join(str(part) for part in newest)
    return [
        f"  {_NOTIF_COMPANION}: minSpecVersion={declared!r} is below spec v{newest_text}, "
        "the newest NOTIF- rule in spec/12-conformance.md"
    ]


def find_missing_tags(
    spec_version: str,
    manifests: dict[str, dict[str, str]],
    matrix_rows: list[dict[str, object]],
    tags: set[str],
) -> dict[str, list[str]]:
    """Return a dict ``{missing_tag: [reason, ...]}`` for every absent tag.

    Sources contributing required tags:

    * ``spec/VERSION`` → ``spec-v<version>``
    * each flavor manifest ``version`` → ``<flavor>-v<version>``
      (plus ``v<version>`` for SwiftPM)
    * each matrix row flavor cell → ``<flavor>-v<cell_version>``
      (plus ``v<cell_version>`` for SwiftPM)
    * each matrix row with a stable-flavor release → ``spec-vX.Y.0``
    """
    missing: dict[str, list[str]] = {}

    def _want(tag: str, reason: str) -> None:
        if tag not in tags:
            missing.setdefault(tag, []).append(reason)

    # From spec/VERSION
    _want(f"spec-v{spec_version}", f"spec/VERSION={spec_version!r}")

    # From each flavor manifest
    for flavor, info in sorted(manifests.items()):
        ver = info.get("version", "")
        if ver:
            tag_prefix = info.get("tag_prefix") or flavor.split("/", 1)[0]
            _want(f"{tag_prefix}-v{ver}", f"{flavor} manifest version={ver!r}")
            if flavor == "swift":
                _want(f"v{ver}", f"swift manifest version={ver!r} (SwiftPM semantic tag)")

    # From matrix rows
    for row in matrix_rows:
        if row.get("source_only"):
            continue
        spec_row = str(row.get("spec_row", ""))
        m = _SPEC_ROW_RE.match(spec_row)
        if not m:
            continue
        spec_xy = m.group(1)
        spec_canonical = f"{spec_xy}.0"

        # A historical row may record a source-only, pre-1.0 Rust line even
        # when no repository/spec release was tagged. Stable-flavor claims
        # are what promote the row to a tagged repository release.
        rust_versions = _versions(row, "rust")
        rust_has_stable_release = any(not version.startswith("0.") for version in rust_versions)
        has_stable_release = rust_has_stable_release or any(
            row.get(flavor, []) for flavor in FLAVORS if flavor != "rust"
        )
        if has_stable_release:
            if not row.get("legacy_semantic_tag_only"):
                _want(
                    f"spec-v{spec_canonical}",
                    f"compatibility-matrix.md row {spec_row!r}",
                )

        for flavor in FLAVORS:
            for ver in _versions(row, flavor):
                _want(
                    f"{flavor}-v{ver}",
                    f"compatibility-matrix.md row {spec_row!r} [{flavor}={ver!r}]",
                )
                if flavor == "swift":
                    _want(
                        f"v{ver}",
                        f"compatibility-matrix.md row {spec_row!r} "
                        f"[swift={ver!r}] (SwiftPM semantic tag)",
                    )

    return missing


def current_development_versions(
    spec_version: str,
    manifests: dict[str, dict[str, str]],
    matrix_rows: list[dict[str, object]],
) -> set[str]:
    """Return untagged versions belonging to the active source line.

    The current matrix row is a source-history range, not a publication claim.
    A version in that row becomes a release claim only once its immutable tag
    exists; until then it remains valid in-development history.
    """
    versions = {spec_version}
    versions.update(
        info["version"]
        for info in manifests.values()
        if info.get("unreleased") == "true" and info.get("version")
    )
    spec_parts = spec_version.split(".")
    current_row = f"{spec_parts[0]}.{spec_parts[1]}.x"
    row = next(
        (candidate for candidate in matrix_rows if candidate.get("spec_row") == current_row),
        None,
    )
    if row is None:
        return versions

    for flavor in FLAVORS:
        versions.update(_versions(row, flavor))

    for flavor in FLAVORS:
        manifest = manifests.get(flavor)
        if manifest is None or manifest.get("require_current_spec") != "true":
            continue
        version = manifest.get("version", "")
        if (
            version
            and manifest.get("min_spec_version") == spec_version
            and version in row.get(flavor, [])  # type: ignore[operator]
        ):
            versions.add(version)
    return versions


def current_development_tags(
    spec_version: str,
    manifests: dict[str, dict[str, str]],
    matrix_rows: list[dict[str, object]],
) -> set[str]:
    """Return exact tag identities belonging to the active source line."""
    tags = {f"spec-v{spec_version}"}
    spec_parts = spec_version.split(".")
    if len(spec_parts) >= 2:
        current_row = f"{spec_parts[0]}.{spec_parts[1]}.x"
        row = next(
            (candidate for candidate in matrix_rows if candidate.get("spec_row") == current_row),
            None,
        )
        if row is not None:
            canonical = f"{spec_parts[0]}.{spec_parts[1]}.0"
            tags.add(f"spec-v{canonical}")
            for flavor in FLAVORS:
                tags.update(f"{flavor}-v{version}" for version in _versions(row, flavor))
            tags.update(f"v{version}" for version in _versions(row, "swift"))

    for flavor, info in manifests.items():
        version = info.get("version", "")
        if info.get("unreleased") == "true" and version:
            prefix = info.get("tag_prefix") or flavor.split("/", 1)[0]
            tags.add(f"{prefix}-v{version}")
            if flavor == "swift":
                tags.add(f"v{version}")
    return tags


def validate_semver_values(
    spec_version: str,
    manifests: dict[str, dict[str, str]],
    matrix_rows: list[dict[str, object]],
) -> list[str]:
    """Return issues for version claims that are not exact stable SemVer."""
    issues: list[str] = []

    def check(source: str, value: object) -> None:
        if not isinstance(value, str) or not _STABLE_SEMVER_RE.fullmatch(value):
            issues.append(f"  {source}={value!r} is not exact stable SemVer (X.Y.Z)")

    check("spec/VERSION", spec_version)
    for flavor, info in sorted(manifests.items()):
        version = info.get("version", "")
        check(f"{flavor} version", version)
        min_spec = info.get("min_spec_version", "")
        check(f"{flavor} min-spec version", min_spec)

    for row in matrix_rows:
        spec_row = str(row.get("spec_row", ""))
        if not _SPEC_ROW_RE.fullmatch(spec_row):
            issues.append(f"  compatibility-matrix.md spec row {spec_row!r} is not exact X.Y.x")
        for flavor in FLAVORS:
            for version in _versions(row, flavor):
                check(
                    f"compatibility-matrix.md row {spec_row!r} {flavor} version",
                    version,
                )
    return issues


# ─── reporting ────────────────────────────────────────────────────────


def _render_indev_note(
    lines: list[str],
    spec_version: str,
    indev_tags: dict[str, list[str]],
) -> None:
    """Append the in-development (current, untagged) note to ``lines``."""
    lines.append("")
    lines.append(
        f"Note: {len(indev_tags)} tag(s) for current in-development source lines"
        f" implementing spec v{spec_version} absent (tagged at release — OK):"
    )
    for tag in sorted(indev_tags):
        reasons = "; ".join(sorted(set(indev_tags[tag])))
        lines.append(f"  IN-DEV   {tag:<40}  ← {reasons}")


def _render_info_note(lines: list[str], info_tags: dict[str, list[str]]) -> None:
    """Append the pre-v2.0 informational note to ``lines``."""
    lines.append("")
    lines.append(
        f"Note: {len(info_tags)} pre-v{MIN_ENFORCED_MAJOR}.0 tag(s) absent"
        " (informational only; not enforced):"
    )
    for tag in sorted(info_tags):
        reasons = "; ".join(sorted(set(info_tags[tag])))
        lines.append(f"  INFO     {tag:<40}  ← {reasons}")


def render_report(
    spec_version: str,
    manifests: dict[str, dict[str, str]],
    matrix_rows: list[dict[str, object]],
    msv_issues: list[str],
    missing_tags: dict[str, list[str]],
    info_tags: dict[str, list[str]] | None = None,
    indev_tags: dict[str, list[str]] | None = None,
) -> str:
    lines: list[str] = []
    lines.append(f"spec/VERSION: {spec_version}")
    lines.append(f"Manifests found: {', '.join(sorted(manifests)) or '(none)'}")
    lines.append(f"Matrix rows parsed: {len(matrix_rows)}")
    lines.append("")

    if not msv_issues and not missing_tags:
        lines.append("OK: all manifest versions, matrix rows, and git tags are consistent.")
        if indev_tags:
            _render_indev_note(lines, spec_version, indev_tags)
        if info_tags:
            _render_info_note(lines, info_tags)
        return "\n".join(lines)

    if msv_issues:
        lines.append(
            "Version issues (minSpecVersion must equal spec/VERSION, or cover the newest"
            " NOTIF- rule for VMx.Notifications; every current version needs a substantive"
            " CHANGELOG section):"
        )
        lines.extend(msv_issues)
        lines.append("")

    if missing_tags:
        lines.append(f"Missing git tags ({len(missing_tags)} total):  [claim  →  expected tag]")
        for tag in sorted(missing_tags):
            reasons = "; ".join(sorted(set(missing_tags[tag])))
            lines.append(f"  MISSING  {tag:<40}  ← {reasons}")

    if indev_tags:
        _render_indev_note(lines, spec_version, indev_tags)

    if info_tags:
        _render_info_note(lines, info_tags)

    return "\n".join(lines)


# ─── CLI ──────────────────────────────────────────────────────────────


def main(argv: Iterable[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--repo-root",
        default=str(Path(__file__).resolve().parents[1]),
        help="Repository root (default: parent of this script).",
    )
    parser.add_argument(
        "--release-tag",
        help="Release tag being published; requires an empty flavor [Unreleased] section.",
    )
    args = parser.parse_args(list(argv) if argv is not None else None)
    repo_root = Path(args.repo_root).resolve()

    # Guard: required files must exist before any parsing.
    spec_version_file = repo_root / "spec" / "VERSION"
    if not spec_version_file.is_file():
        print(f"ERROR: spec/VERSION not found at {spec_version_file}", file=sys.stderr)
        return 2

    matrix_file = repo_root / "compatibility-matrix.md"
    if not matrix_file.is_file():
        print(
            f"ERROR: compatibility-matrix.md not found at {matrix_file}",
            file=sys.stderr,
        )
        return 2

    spec_version = parse_spec_version(repo_root)
    manifests = collect_manifests(repo_root)
    try:
        matrix_rows = parse_matrix(matrix_file)
    except ValueError as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 1
    try:
        tags = get_git_tags(repo_root)
    except (OSError, subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
        print(f"ERROR: unable to inspect git tags: {error}", file=sys.stderr)
        return 2

    msv_issues = validate_semver_values(spec_version, manifests, matrix_rows)
    msv_issues.extend(check_min_spec_versions(spec_version, manifests))
    msv_issues.extend(check_notifications_min_spec(repo_root, manifests))
    msv_issues.extend(check_changelog_sections(repo_root, manifests))
    for adapter in _NPM_ADAPTERS:
        msv_issues.extend(check_react_changelog_section(repo_root, adapter))
    msv_issues.extend(check_unreleased_source_placement(repo_root, manifests))
    msv_issues.extend(check_dated_changelog_headings(repo_root, manifests, tags))
    if any(
        flavor in manifests
        for flavor in (
            "csharp/VMx.Notifications",
            "csharp/VMx.Extensions.DependencyInjection",
        )
    ):
        msv_issues.extend(
            check_csharp_unreleased_structure(repo_root / "langs/csharp/CHANGELOG.md")
        )
    if args.release_tag:
        flavor = release_flavor(args.release_tag)
        if not flavor:
            msv_issues.append(f"  unsupported release tag: {args.release_tag!r}")
        else:
            package = csharp_release_package(args.release_tag) if flavor == "csharp" else ""
            changelog = (
                repo_root / "packages" / flavor / "CHANGELOG.md"
                if flavor in _NPM_ADAPTERS
                else repo_root / "langs" / flavor / "CHANGELOG.md"
            )
            msv_issues.extend(check_release_unreleased(changelog, package))
            if flavor == "python":
                msv_issues.extend(check_release_breaking_major(changelog, args.release_tag, tags))
    typescript_version = manifests.get("typescript", {}).get("version", "")
    if typescript_version:
        msv_issues.extend(check_typescript_example_locks(repo_root, typescript_version))
    react_version = _adapter_versions(repo_root).get("react", "")
    if react_version:
        msv_issues.extend(check_react_example_locks(repo_root, react_version))
    rust_version = manifests.get("rust", {}).get("version", "")
    if rust_version:
        msv_issues.extend(check_rust_example_locks(repo_root, rust_version))
    all_missing = find_missing_tags(spec_version, manifests, matrix_rows, tags)

    # Carve out current source lines first. Flavor package versions can advance
    # independently while their min-spec and current matrix row stay pinned to
    # spec/VERSION; none of those tags exists until release.
    development_tags = current_development_tags(spec_version, manifests, matrix_rows)
    indev_missing = {
        tag: reasons for tag, reasons in all_missing.items() if tag in development_tags
    }
    remaining = {
        tag: reasons for tag, reasons in all_missing.items() if tag not in development_tags
    }

    # Split the rest into enforced (major >= MIN_ENFORCED_MAJOR) and
    # informational (major < MIN_ENFORCED_MAJOR, e.g. pre-2.0 legacy rows).
    enforced_missing, info_missing = partition_missing_tags(remaining)

    report = render_report(
        spec_version,
        manifests,
        matrix_rows,
        msv_issues,
        enforced_missing,
        info_missing or None,
        indev_missing or None,
    )
    print(report)

    if msv_issues or enforced_missing:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
