from __future__ import annotations

import argparse
import html
import os
import re
import textwrap
import unicodedata
from dataclasses import dataclass
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlparse, urlsplit

import yaml
from markdown_it import MarkdownIt

from scripts.docs import build_docs, naming
from scripts.docs.links import (
    find_html_link_attributes,
    find_links,
    find_reference_links,
    is_forbidden,
    is_site_url,
    table_line_indexes,
)
from scripts.docs.manifest import load_manifest
from scripts.docs.opener import load_opener
from scripts.docs.repository_urls import repository_path, repository_path_exists, tracked_tree
from scripts.docs.snippets import checked_snippet_pages, checked_snippets
from scripts.docs.transforms import WIKI_BASE_PATH

PLACEHOLDER_RE = re.compile(r"\b(TODO|TBD|FIXME)\b")
# CommonMark backslash-escapes any ASCII punctuation; mdformat forces `C#` at the
# end of an ATX heading to `C\#` (a trailing `#` would otherwise read as a closing
# sequence). Unescape before comparing an H1 to its manifest label so the label can
# stay clean (`C#`) on every rendered surface while the on-disk heading keeps the
# escape mdformat requires.
MD_ESCAPE_RE = re.compile(r"\\([!-/:-@\[-`{-~])")
ATX_HEADING_RE = re.compile(r"^(#{2,6})\s+(.+?)\s*$")
NUMBER_PREFIX_RE = re.compile(r"^(\d+(?:\.\d+)*)(\.)?\s+")
HTML_HEADING_RE = re.compile(r"<\s*h[1-6](?:\s|>)", re.IGNORECASE)
ANY_ATX_HEADING_RE = re.compile(r"^#{1,6}\s+(.+?)\s*$", re.MULTILINE)
HTML_ID_RE = re.compile(r'<(?:a|h[1-6])\b[^>]*\bid=["\']([^"\']+)["\']', re.IGNORECASE)
WIKI_TAB_RE = re.compile(r'^\s*===\+?\s+"')
WIKI_LINK_RE = re.compile(r"\[\[(?P<label>[^\]\r\n]+)\|(?P<target>[^\]\r\n]+)\]\]")
DECORATIVE_STATUS_ICON_RE = re.compile(r"[✓✔✅❌✗✘]")
# Section headings use Title Case: every word starts with a capital letter.
# Code spans and these lowercase proper names are exempt.
LOWERCASE_HEADING_WORDS = frozenset({"asyncio", "tkinter", "hello_vmx", "hello", "vmx", "etc."})
CODE_SPAN_RE = re.compile(r"`[^`\n]*`")
HEADING_WORD_RE = re.compile(r"`[^`]*`|[^\s`-]+")
HISTORICAL_AUDIT_NOTICE = (
    "> Historical audit record. This document captures a point-in-time review and may "
    "contain superseded paths, versions, findings, or conclusions. For current behavior, "
    "use the specification and current documentation."
)
OPENER_START = "<!-- vmx-opener:start -->"
OPENER_END = "<!-- vmx-opener:end -->"

STANDALONE_NUMBERED_DOCS = (
    Path("langs/rust/README.md"),
    Path("langs/csharp/packaging/VMx/README.md"),
    Path("langs/csharp/packaging/VMx.Notifications/README.md"),
    Path("langs/csharp/packaging/VMx.Extensions.DependencyInjection/README.md"),
    Path("examples/python/nicegui/notes_showcase/README.md"),
)
# Path parts that name build output, caches and dependency trees, not documentation.
REPO_SURFACE_EXCLUDED_PARTS = frozenset(
    {
        ".build",
        ".venv",
        "_build",
        "audit",
        "bin",
        "generated",
        "node_modules",
        "obj",
        "superpowers",
        "target",
    }
)
# Directories whose Markdown links the gate resolves, beside the root-level *.md files.
LINK_CHECK_ROOTS = (
    "docs/content",
    "docs/maintenance",
    "langs",
    "packages",
    "examples",
    "tools",
    "spec",
    "starters",
    "benchmarks",
)
# Package README sources: a registry shows each one as the package description, and
# a registry has no repository files, so every link and image must be absolute https.
PACKAGE_README_SOURCES = (
    Path("langs/python/README.md"),
    Path("langs/typescript/README.md"),
    Path("packages/react/README.md"),
    Path("packages/vue/README.md"),
    Path("langs/rust/README.md"),
    Path("langs/csharp/packaging/VMx/README.md"),
    Path("langs/csharp/packaging/VMx.Notifications/README.md"),
    Path("langs/csharp/packaging/VMx.Extensions.DependencyInjection/README.md"),
)
# The manifest that holds the source version of each package, and the pattern that
# reads it. docs/versions.yaml holds the published versions (CONTRIBUTING.md §4.7).
VERSION_SOURCES = {
    "python": ("langs/python/src/vmx/__about__.py", r'^__version__ = "([^"]+)"'),
    "csharp": ("langs/csharp/src/VMx/VMx.csproj", r"<Version>([^<]+)</Version>"),
    "csharp-notifications": (
        "langs/csharp/src/VMx.Notifications/VMx.Notifications.csproj",
        r"<Version>([^<]+)</Version>",
    ),
    "csharp-dependency-injection": (
        "langs/csharp/src/VMx.Extensions.DependencyInjection/"
        "VMx.Extensions.DependencyInjection.csproj",
        r"<Version>([^<]+)</Version>",
    ),
    "typescript": ("langs/typescript/package.json", r'^  "version": "([^"]+)"'),
    "swift": ("langs/swift/Sources/VMx/Version.swift", r'static let current = "([^"]+)"'),
    "rust": ("langs/rust/Cargo.toml", r'^version = "([^"]+)"'),
    "react": ("packages/react/package.json", r'^  "version": "([^"]+)"'),
    "vue": ("packages/vue/package.json", r'^  "version": "([^"]+)"'),
}
PUBLISHED_VERSIONS = "docs/versions.yaml"
VERSION_RE = re.compile(r"\d+\.\d+\.\d+(?:[-+.]?[0-9A-Za-z])*")
# Every hand-written copy of a current package version: the page, a pattern with one
# group per version, and the key of each group. A pattern matches the page text with
# each run of whitespace read as one space, and it must match exactly once. A line that
# records a past check or states a requirement is not a copy and has no row.
VERSION_COPIES = (
    ("README.md", r'thekaveh/VMx\.git", from: "(\S+)"', ("published.swift",)),
    (
        "docs/content/flavors/rust.md",
        r"Version: `vmx-rs` (\S+) implements",
        ("source.rust",),
    ),
    (
        "docs/content/flavors/swift.md",
        r"Current source: Swift (\S+) implementing",
        ("source.swift",),
    ),
    (
        "docs/content/flavors/typescript.md",
        r"Current source: TypeScript (\S+) implementing",
        ("source.typescript",),
    ),
    (
        "docs/content/getting-started/python.md",
        r"PyPI provides `vmx` (\S+)\. ",
        ("published.python",),
    ),
    (
        "docs/content/getting-started/rust.md",
        r"Rust source line v(\S+) declares",
        ("source.rust",),
    ),
    (
        "docs/content/getting-started/swift.md",
        r"Swift source line (\S+) covers",
        ("source.swift",),
    ),
    (
        "docs/content/getting-started/swift.md",
        r"The SwiftPM tag (\S+) implements",
        ("published.swift",),
    ),
    (
        "docs/content/getting-started/upgrading-typescript.md",
        r"\| `@thekaveh/vmx` \| (\S+) \| Published on npm",
        ("published.typescript",),
    ),
    (
        "docs/content/getting-started/upgrading-typescript.md",
        r"\| `@thekaveh/vmx-react` \| (\S+) \| Published on npm",
        ("published.react",),
    ),
    (
        "docs/content/installation.md",
        r"Pin `vmx==(\S+)` to reproduce",
        ("published.python",),
    ),
    (
        "docs/content/installation.md",
        r'thekaveh/VMx\.git", from: "(\S+)"',
        ("published.swift",),
    ),
    (
        "docs/content/installation.md",
        r"SwiftPM resolves the tag `v(\S+)`, which implements spec \S+ "
        r"The matching `swift-v(\S+)` GitHub Release",
        ("published.swift", "published.swift"),
    ),
    (
        "docs/content/integration/react.md",
        r"Version (\S+) is published on npm",
        ("published.react",),
    ),
    (
        "docs/content/integration/react.md",
        r"describes the unreleased `@thekaveh/vmx-react` (\S+) source line\. npm serves (\S+), so",
        ("source.react", "published.react"),
    ),
    (
        "docs/content/integration/react.md",
        r"not yet on npm; (\S+) does not contain ADR-0213",
        ("published.typescript",),
    ),
    (
        "docs/content/primitives/services-messages-dispatching.md",
        r"PyPI (\S+) does not include this operation-loop behavior",
        ("published.python",),
    ),
    ("langs/csharp/README.md", r"\*\*v(\S+)\*\* — implements spec", ("source.csharp",)),
    (
        "langs/csharp/README.md",
        r"`VMx\.Extensions\.DependencyInjection` (\S+) adds",
        ("source.csharp-dependency-injection",),
    ),
    (
        "langs/csharp/README.md",
        r"`VMx\.Notifications` (\S+) adds",
        ("source.csharp-notifications",),
    ),
    (
        "langs/csharp/README.md",
        r"depends on `VMx` >= (\S+)\. `VMx\.Notifications` depends on `VMx` `\[(\S+), ",
        ("source.csharp", "source.csharp"),
    ),
    ("langs/csharp/README.md", r"source tree implements v(\S+)\. ", ("source.csharp",)),
    ("langs/python/README.md", r"\*\*v(\S+)\*\* — implements spec", ("source.python",)),
    ("langs/python/README.md", r"PyPI serves `vmx` (\S+), which", ("published.python",)),
    ("langs/python/README.md", r"the unpublished (\S+) line", ("source.python",)),
    ("langs/python/README.md", r"`TreeSelection`, are not in (\S+)\. ", ("published.python",)),
    ("langs/rust/README.md", r"\*\*v(\S+)\*\* implements spec", ("source.rust",)),
    ("langs/swift/README.md", r"\*\*v(\S+) source — total parity", ("source.swift",)),
    (
        "langs/swift/README.md",
        r"VMx Swift (\S+) \(implements spec \S+ is publicly installable from the repository "
        r"root\. SwiftPM resolves the immutable semantic tag `v(\S+)`; the matching operational "
        r"tag `swift-v(\S+)` provides the \[GitHub Release\]\(\S+/swift-v(\S+)\)",
        ("published.swift", "published.swift", "published.swift", "published.swift"),
    ),
    ("langs/swift/README.md", r'thekaveh/VMx\.git", from: "(\S+)"', ("published.swift",)),
    ("langs/typescript/README.md", r"\*\*v(\S+) source\*\*", ("source.typescript",)),
    ("langs/typescript/README.md", r"Version (\S+) is on npm", ("published.typescript",)),
    (
        "langs/typescript/README.md",
        r"the (\S+) source line is not published",
        ("source.typescript",),
    ),
    ("packages/react/README.md", r"npm serves (\S+), which", ("published.react",)),
    ("packages/react/README.md", r"the unpublished (\S+) line", ("source.react",)),
    ("packages/react/README.md", r"are not in (\S+)\. To use", ("published.react",)),
    (
        "compatibility-matrix.md",
        r"\[\^current\]: C# (\S+), Python (\S+), TypeScript (\S+), and Swift (\S+) are",
        ("source.csharp", "source.python", "source.typescript", "source.swift"),
    ),
    (
        "compatibility-matrix.md",
        r"Python (\S+) is publicly installable from PyPI, Swift (\S+) through SwiftPM, "
        r"and TypeScript (\S+) from npm",
        ("published.python", "published.swift", "published.typescript"),
    ),
    ("compatibility-matrix.md", r"the current one is (\S+), which declares", ("source.rust",)),
    (
        "compatibility-matrix.md",
        r"PyPI's latest Python release is (\S+)\. ",
        ("published.python",),
    ),
    # The newest row of each adapter table is the source version.
    (
        "compatibility-matrix.md",
        r"\| React \| RxJS \| Registry status \|[ |-]+(\S+) \|",
        ("source.react",),
    ),
    (
        "compatibility-matrix.md",
        r"\| Vue \| RxJS \| Registry status \|[ |-]+(\S+) \|",
        ("source.vue",),
    ),
    (
        "compatibility-matrix.md",
        r"\| `VMx\.Extensions\.DependencyInjection` \| (\S+) \|",
        ("source.csharp-dependency-injection",),
    ),
    (
        "compatibility-matrix.md",
        r"\| `VMx\.Notifications` \| (\S+) \|",
        ("source.csharp-notifications",),
    ),
    (
        "compatibility-matrix.md",
        r"the `VMx` (\S+) core project\. `VMx\.Extensions\.DependencyInjection` packs with "
        r"the minimum `VMx >= (\S+)`\. `VMx\.Notifications` calls `VMx` internals, so it "
        r"packs with `VMx` `\[(\S+), ",
        ("source.csharp", "source.csharp", "source.csharp"),
    ),
)
# The two pages with an availability table, and the package key of each table row.
AVAILABILITY_PAGES = ("README.md", "docs/content/index.md")
AVAILABILITY_HEADER = ["Flavor", "Public package", "Source line"]
AVAILABILITY_ROWS = {
    "Python": "python",
    "Swift": "swift",
    "TypeScript": "typescript",
    "React adapter": "react",
    "Vue adapter": "vue",
    "C#": "csharp",
    "Rust": "rust",
}


@dataclass(frozen=True)
class Finding:
    severity: str
    message: str


def _scan_markdown(root: Path) -> list[Path]:
    return sorted(path for path in root.rglob("*.md") if path.is_file())


class _AccessibleHtmlParser(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.accessible_text: list[str] = []

    def handle_starttag(
        self,
        tag: str,
        attrs: list[tuple[str, str | None]],
    ) -> None:
        attributes = {name.lower(): value or "" for name, value in attrs}
        if tag.lower() == "img" and attributes.get("alt"):
            self.accessible_text.append(attributes["alt"])
        elif attributes.get("aria-label"):
            self.accessible_text.append(attributes["aria-label"])


def _visible_markdown_text(markdown: str) -> str:
    parsed = MarkdownIt("commonmark").parseInline(markdown)
    if len(parsed) != 1 or parsed[0].children is None:
        return ""
    visible: list[str] = []
    for token in parsed[0].children:
        if token.type in {"text", "code_inline", "image"}:
            visible.append(token.content)
        elif token.type == "html_inline":
            parser = _AccessibleHtmlParser()
            parser.feed(token.content)
            visible.extend(parser.accessible_text)
        elif token.type in {"softbreak", "hardbreak"}:
            visible.append(" ")
    decoded = html.unescape("".join(visible))
    return "".join(
        character for character in decoded if not unicodedata.category(character).startswith("C")
    ).strip()


def _scan_repo_surface_markdown(repo_root: Path) -> list[Path]:
    files = [
        repo_root / name
        for name in (
            "README.md",
            "CONTRIBUTING.md",
            "SECURITY.md",
            "CODE_OF_CONDUCT.md",
            "compatibility-matrix.md",
        )
        if (repo_root / name).is_file()
    ]
    for root_name in ("docs/content", "docs/maintenance", "examples", "langs", "packages", "tools"):
        for path in _scan_markdown(repo_root / root_name):
            if REPO_SURFACE_EXCLUDED_PARTS.intersection(path.relative_to(repo_root).parts):
                continue
            files.append(path)
    return sorted(set(files))


def _scan_link_checked_markdown(repo_root: Path) -> list[Path]:
    """Return the Markdown files whose repository-local links the gate resolves."""
    files = {path for path in repo_root.glob("*.md") if path.is_file()}
    for root_name in LINK_CHECK_ROOTS:
        for path in _scan_markdown(repo_root / root_name):
            if REPO_SURFACE_EXCLUDED_PARTS.intersection(path.relative_to(repo_root).parts):
                continue
            files.add(path)
    return sorted(files)


def _normalized_opener_paragraphs(markdown: str) -> list[str]:
    if OPENER_START not in markdown or OPENER_END not in markdown:
        return []
    opening = markdown.split(OPENER_START, 1)[1].split(OPENER_END, 1)[0]
    paragraphs: list[str] = []
    for paragraph in re.split(r"\n\s*\n", opening):
        if not paragraph.strip():
            continue
        visible_text = html.unescape(re.sub(r"<[^>]+>", " ", paragraph))
        paragraphs.append(" ".join(visible_text.split()))
    return paragraphs


def _has_canonical_poster(markdown: str, expected_source: str, expected_alt: str) -> bool:
    for match in re.finditer(r"<img\b(?P<attrs>[^>]*)>", markdown, re.IGNORECASE):
        attributes = {
            name.lower(): html.unescape(value)
            for name, _quote, value in re.findall(
                r"([A-Za-z_:][-A-Za-z0-9_:.]*)\s*=\s*([\"'])(.*?)\2",
                match.group("attrs"),
            )
        }
        if attributes.get("src") == expected_source and attributes.get("alt") == expected_alt:
            return True
    return False


def check_project_opening(repo_root: Path) -> list[Finding]:
    findings: list[Finding] = []
    try:
        opener = load_opener(repo_root / "docs/opener.yaml", repo_root)
    except ValueError as error:
        return [Finding("error", str(error))]

    expected_paragraphs = [opener.tagline, opener.summary]
    surfaces = (
        (Path("README.md"), "VMx"),
        (Path("docs/content/index.md"), "1. VMx"),
    )
    for relative, title in surfaces:
        path = repo_root / relative
        markdown = path.read_text(encoding="utf-8")
        if _normalized_opener_paragraphs(markdown) != expected_paragraphs:
            findings.append(
                Finding(
                    "error",
                    f"{relative}: project opening differs from canonical summary",
                )
            )
        expected_source = os.path.relpath(
            str(opener.poster_source), start=str(relative.parent or Path("."))
        )
        if not _has_canonical_poster(markdown, expected_source, opener.poster_alt):
            findings.append(
                Finding(
                    "error",
                    f"{relative}: canonical project poster is missing or inconsistent",
                )
            )
        poster_tag = f'<img src="{expected_source}" alt="{opener.poster_alt}" width="100%">'
        expected_prefix = f'<p align="center">\n  {poster_tag}\n</p>'
        centered_tagline = f'<p align="center"><strong>{opener.tagline}</strong></p>'
        centered_summary = f'<p align="center">{opener.summary}</p>'
        expected_hero = "\n\n".join(
            (
                expected_prefix,
                f'<h1 align="center">{title}</h1>',
                OPENER_START,
                centered_tagline,
                centered_summary,
                OPENER_END,
            )
        )
        if not markdown.startswith(expected_hero):
            findings.append(
                Finding(
                    "error",
                    f"{relative}: ordered centered hero differs from the canonical contract",
                )
            )
    return findings


def _package_versions(repo_root: Path) -> dict[str, str | None]:
    """Return the version of each `source.<package>` and `published.<package>` key.

    A published version is None until the first registry release.
    """
    versions: dict[str, str | None] = {}
    for package, (relative, pattern) in VERSION_SOURCES.items():
        manifest = (repo_root / relative).read_text(encoding="utf-8")
        found = re.findall(pattern, manifest, re.MULTILINE)
        if len(found) != 1:
            raise ValueError(f"{relative}: expected one source version, found {len(found)}")
        versions[f"source.{package}"] = found[0]
    data = yaml.safe_load((repo_root / PUBLISHED_VERSIONS).read_text(encoding="utf-8"))
    published = data.get("published") if isinstance(data, dict) else None
    if not isinstance(published, dict) or set(published) != set(VERSION_SOURCES):
        raise ValueError(
            f"{PUBLISHED_VERSIONS}: published must name exactly {', '.join(VERSION_SOURCES)}"
        )
    for package, version in published.items():
        if version is not None and not VERSION_RE.fullmatch(str(version)):
            raise ValueError(
                f"{PUBLISHED_VERSIONS}: published.{package} is {version!r}, "
                "not a quoted version or null"
            )
        versions[f"published.{package}"] = version
    return versions


def _availability_table(markdown: str) -> list[list[str]]:
    """Return the cells of each body row of every availability table in the page."""
    rows: list[list[str]] = []
    inside = False
    for line in markdown.splitlines():
        if not line.startswith("|"):
            inside = False
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if cells == AVAILABILITY_HEADER:
            inside = True
        elif inside and set("".join(cells)) != {"-"}:
            rows.append(cells)
    return rows


def check_package_versions(repo_root: Path) -> list[Finding]:
    """Compare every hand-written package version with its one source.

    A source version comes from the package manifest and a published version from
    docs/versions.yaml. A copy that a page reworded, repeated or removed is a finding
    too, so no copy can leave the gate unnoticed.
    """
    try:
        versions = _package_versions(repo_root)
    except ValueError as error:
        return [Finding("error", str(error))]

    findings: list[Finding] = []

    def compare(relative: str, key: str, found: str) -> None:
        expected = versions[key] or "not published"
        if found != expected:
            findings.append(
                Finding("error", f"{relative}: {key} is {expected}, the page says {found}")
            )

    for relative, pattern, keys in VERSION_COPIES:
        text = " ".join((repo_root / relative).read_text(encoding="utf-8").split())
        matches = list(re.finditer(pattern, text))
        if len(matches) != 1:
            problem = f"found {len(matches)} times" if matches else "not found"
            findings.append(Finding("error", f"{relative}: version copy {problem}: {pattern}"))
        for match in matches:
            for key, found in zip(keys, match.groups(), strict=True):
                compare(relative, key, found)

    for relative in AVAILABILITY_PAGES:
        rows = _availability_table((repo_root / relative).read_text(encoding="utf-8"))
        labels = [row[0] for row in rows]
        if sorted(labels) != sorted(AVAILABILITY_ROWS) or any(len(row) != 3 for row in rows):
            findings.append(
                Finding(
                    "error",
                    f"{relative}: the availability table must have one three-cell row for each of "
                    f"{', '.join(AVAILABILITY_ROWS)}; found {', '.join(labels) or 'no table'}",
                )
            )
            continue
        for label, public, source in rows:
            package = AVAILABILITY_ROWS[label]
            compare(relative, f"source.{package}", source)
            # The cell names the version in its text and in its link: report it once.
            named = sorted(set(VERSION_RE.findall(public)))
            if "Not yet published" in public:
                named.append("not published")
            compare(relative, f"published.{package}", ", ".join(named) or public)
    return findings


def check_self_containment(repo_root: Path) -> list[Finding]:
    findings: list[Finding] = []
    for surface, root in (
        ("site", repo_root / "generated/site"),
        ("wiki", repo_root / "generated/wiki"),
    ):
        for path in _scan_markdown(root):
            text = path.read_text(encoding="utf-8")
            links = find_links(text)
            for link in links:
                if not link.image and not _visible_markdown_text(link.label):
                    findings.append(
                        Finding(
                            "error",
                            f"{path}: generated link has a whitespace-only label",
                        )
                    )
            targets = [link.target for link in links]
            targets.extend(attribute.target for attribute in find_html_link_attributes(text))
            for target in targets:
                if is_forbidden(target, surface):
                    findings.append(Finding("error", f"{path}: forbidden {surface} link {target}"))
    for path in _scan_repo_surface_markdown(repo_root):
        text = path.read_text(encoding="utf-8")
        targets = [link.target for link in find_links(text)]
        targets.extend(attribute.target for attribute in find_html_link_attributes(text))
        content_page = path.relative_to(repo_root).parts[:2] == ("docs", "content")
        for target in targets:
            if content_page and is_site_url(target):
                findings.append(
                    Finding(
                        "error",
                        f"{path.relative_to(repo_root)}: docs/content page links the site; "
                        f"link the source page instead: {target}",
                    )
                )
            elif is_forbidden(target, "repo"):
                findings.append(
                    Finding(
                        "error",
                        f"{path.relative_to(repo_root)}: forbidden repo-surface link {target}",
                    )
                )
    return findings


def _relative_target_exists(source: Path, target: str, repo_root: Path) -> bool:
    """Resolve a relative target as GitHub does: lexically, never through a symlink."""
    clean = target.split("#", 1)[0].split("?", 1)[0]
    if not clean or clean.startswith(("#", "http://", "https://", "mailto:")):
        return True
    candidate = Path(os.path.normpath(source.parent / clean))
    try:
        parts = candidate.relative_to(repo_root).parts
    except ValueError:
        return False
    current = repo_root
    for part in parts:
        current /= part
        if current.is_symlink():
            return False
    return candidate.exists()


def _relative_target_path(source: Path, target: str) -> Path | None:
    clean = target.split("#", 1)[0].split("?", 1)[0]
    if clean.startswith(("http://", "https://", "mailto:")):
        return None
    if not clean:
        return source
    candidate = (source.parent / clean).resolve()
    if candidate.is_file():
        return candidate
    return None


def _github_heading_slug(title: str) -> str:
    """Return the anchor GitHub derives from a heading's visible text.

    GitHub lower-cases the text, removes every character that is not a word
    character, a hyphen or a space, and turns each space into one hyphen. Runs
    of spaces are not merged, so `a / b` gives `a--b`.
    """
    visible = _visible_markdown_text(title).lower()
    return re.sub(r"[^\w\- ]", "", visible).replace(" ", "-")


def _heading_anchors(path: Path) -> set[str]:
    text = _without_fenced_code(path.read_text(encoding="utf-8"))
    anchors = set(HTML_ID_RE.findall(text))
    occurrences: dict[str, int] = {}
    for match in ANY_ATX_HEADING_RE.finditer(text):
        base = _github_heading_slug(match.group(1).rstrip("#").rstrip())
        count = occurrences.get(base, 0)
        occurrences[base] = count + 1
        anchors.add(base if count == 0 else f"{base}-{count}")
    return anchors


def _without_fenced_code(markdown: str) -> str:
    lines = markdown.splitlines(keepends=True)
    hidden: set[int] = set()
    for token in MarkdownIt("commonmark").parse(markdown):
        if token.type in {"fence", "code_block"} and token.map is not None:
            hidden.update(range(*token.map))
    return "".join("\n" if index in hidden else line for index, line in enumerate(lines))


def _is_absolute_https(target: str) -> bool:
    try:
        parts = urlsplit(target)
    except ValueError:
        return False
    return parts.scheme == "https" and bool(parts.netloc)


def _repository_url_target(
    target: str,
    repo_root: Path,
    tracked: tuple[set[str], set[str]] | None,
) -> tuple[Path | None, str | None]:
    """Resolve a link into this repository's main branch to a file in repo_root.

    Return the file (or directory) the URL names and no problem, or None and the
    problem. A URL outside the main branch of this repository is not checked.
    Both RepositoryUrlError and the ValueError from a malformed URL are reported
    with their own messages.
    """
    try:
        mapped = repository_path(target)
    except ValueError as error:
        return None, f"{error}: {target}"
    if mapped is None:
        return None, None
    segments, directory = mapped
    if not repository_path_exists(repo_root, segments, directory=directory, tracked=tracked):
        return None, f"target does not exist: {target}"
    return repo_root.joinpath(*segments), None


SITE_BASE_PATH = "/VMx"


def _site_url_findings(repo_root: Path, relative: Path, target: str) -> list[Finding]:
    """Resolve a documentation-site URL against generated/site, with its fragment."""
    parsed = urlsplit(html.unescape(target.strip()))
    route = parsed.path
    if not route.endswith("/") and "." not in route.rsplit("/", 1)[-1]:
        route = f"{route}/"
    site_root = repo_root / "generated/site"
    page = _generated_site_target(site_root / "index.md", site_root, route, SITE_BASE_PATH)
    if page is None:
        return [Finding("error", f"{relative}: site page does not exist: {target}")]
    fragment = unquote(parsed.fragment)
    if fragment and page.suffix == ".md" and fragment not in _heading_anchors(page):
        return [Finding("error", f"{relative}: site heading fragment does not exist: {target}")]
    return []


def check_canonical_links(repo_root: Path) -> list[Finding]:
    """Reject repository-local links whose target or heading fragment is absent.

    Relative links resolve against the file system, lexically and never through
    a symlink. Links into this repository's main branch on GitHub resolve to the
    tracked tree with exact letter case. Reference-style links are rejected in
    docs/content only, where the site and wiki are generated from.
    """
    findings: list[Finding] = []
    tracked = tracked_tree(repo_root)
    for path in _scan_link_checked_markdown(repo_root):
        relative = path.relative_to(repo_root)
        text = _without_fenced_code(path.read_text(encoding="utf-8"))
        if relative.parts[:2] == ("docs", "content"):
            for reference in find_reference_links(text):
                findings.append(
                    Finding(
                        "error",
                        f"{relative}: reference-style links are unsupported; "
                        f"use an inline link for {reference.label}",
                    )
                )
        targets = [link.target for link in find_links(text)]
        targets.extend(attribute.target for attribute in find_html_link_attributes(text))
        for target in targets:
            if is_site_url(target):
                findings.extend(_site_url_findings(repo_root, relative, target))
                continue
            if target.startswith(("http://", "https://")):
                resolved, problem = _repository_url_target(target, repo_root, tracked)
                if problem is not None:
                    findings.append(Finding("error", f"{relative}: {problem}"))
                    continue
                if resolved is None or "#" not in target or resolved.suffix != ".md":
                    continue
                fragment = unquote(target.split("#", 1)[1].split("?", 1)[0])
                if fragment and fragment not in _heading_anchors(resolved):
                    findings.append(
                        Finding(
                            "error",
                            f"{relative}: heading fragment does not exist: {target}",
                        )
                    )
                continue
            if not _relative_target_exists(path, target, repo_root):
                findings.append(
                    Finding(
                        "error",
                        f"{relative}: target does not exist: {target}",
                    )
                )
                continue
            if "#" not in target or target.startswith("mailto:"):
                continue
            fragment = unquote(target.split("#", 1)[1].split("?", 1)[0])
            target_path = _relative_target_path(path, target)
            if (
                fragment
                and target_path is not None
                and fragment not in _heading_anchors(target_path)
            ):
                findings.append(
                    Finding(
                        "error",
                        f"{relative}: heading fragment does not exist: {target}",
                    )
                )
    return findings


def check_package_readme_links(repo_root: Path) -> list[Finding]:
    """Require every link and image in a package README source to be absolute https.

    A registry shows the README without the repository, so a relative target
    cannot resolve there. A same-page `#` link stays allowed.
    """
    findings: list[Finding] = []
    for relative in PACKAGE_README_SOURCES:
        path = repo_root / relative
        if not path.is_file():
            continue
        text = _without_fenced_code(path.read_text(encoding="utf-8"))
        targets = [("image" if link.image else "link", link.target) for link in find_links(text)]
        for attribute in find_html_link_attributes(text):
            kind = "image" if attribute.attribute.lower() == "src" else "link"
            targets.append((kind, attribute.target))
        for kind, target in targets:
            if target.startswith("#") and kind == "link":
                continue
            if not _is_absolute_https(target):
                findings.append(
                    Finding(
                        "error",
                        f"{relative}: package README {kind} must be an absolute https URL: "
                        f"{target}",
                    )
                )
    return findings


def check_generated_wiki_links(repo_root: Path) -> list[Finding]:
    """Reject malformed wiki links and links to absent generated pages."""
    wiki_root = repo_root / "generated/wiki"
    pages = {path.stem for path in wiki_root.glob("*.md")}
    findings: list[Finding] = []
    for path in _scan_markdown(wiki_root):
        text = _without_fenced_code(path.read_text(encoding="utf-8"))
        table_lines = table_line_indexes(text)
        for reference in find_reference_links(text):
            findings.append(
                Finding(
                    "error",
                    f"{path.relative_to(repo_root)}: generated wiki contains an unsupported "
                    f"reference-style link: {reference.label}",
                )
            )
        for line_number, line in enumerate(text.splitlines(), start=1):
            scrubbed = WIKI_LINK_RE.sub("", line)
            if ("[[" in scrubbed or "]]" in scrubbed) and "|" in scrubbed:
                findings.append(Finding("error", f"{path}:{line_number}: malformed wiki link"))
            matches = list(WIKI_LINK_RE.finditer(line))
            if matches and (line.lstrip().startswith("|") or line_number - 1 in table_lines):
                findings.append(
                    Finding(
                        "error",
                        f"{path}:{line_number}: wiki alias link in a table row; "
                        "GitHub splits the row at the alias pipe",
                    )
                )
            for match in matches:
                if "`" in match.group("label"):
                    findings.append(
                        Finding(
                            "error",
                            f"{path}:{line_number}: wiki alias link has a code-span label; "
                            "GitHub does not resolve it",
                        )
                    )
                if not _visible_markdown_text(match.group("label")):
                    findings.append(
                        Finding(
                            "error",
                            f"{path}:{line_number}: wiki link has a whitespace-only label",
                        )
                    )
                target = match.group("target").split("#", 1)[0]
                if target and target not in pages:
                    findings.append(
                        Finding(
                            "error",
                            f"{path}:{line_number}: wiki target does not exist: {target}",
                        )
                    )
    return findings


def check_generated_wiki_tabs(repo_root: Path) -> list[Finding]:
    """Reject MkDocs tab declarations that reach the wiki unadapted."""
    findings: list[Finding] = []
    for path in _scan_markdown(repo_root / "generated/wiki"):
        text = _without_fenced_code(path.read_text(encoding="utf-8"))
        for line_number, line in enumerate(text.splitlines(), start=1):
            if WIKI_TAB_RE.match(line):
                findings.append(
                    Finding(
                        "error",
                        f"{path}:{line_number}: MkDocs tab declaration leaked into the wiki",
                    )
                )
    return findings


def _site_base_path(repo_root: Path) -> str:
    config = repo_root / "mkdocs.yml"
    if not config.is_file():
        return ""
    data = yaml.safe_load(config.read_text(encoding="utf-8")) or {}
    site_url = data.get("site_url", "")
    return urlparse(site_url).path.rstrip("/") if isinstance(site_url, str) else ""


def _generated_site_target(
    source: Path,
    root: Path,
    target: str,
    site_base_path: str,
) -> Path | None:
    clean = unquote(target.split("#", 1)[0].split("?", 1)[0])
    if any(ord(character) < 32 or ord(character) == 127 for character in clean):
        return None
    base = source.parent if source.name == "index.md" else source.with_suffix("")
    if not clean:
        return source
    if clean.startswith("/"):
        if site_base_path:
            if clean != site_base_path and not clean.startswith(f"{site_base_path}/"):
                return None
            clean = clean.removeprefix(site_base_path).lstrip("/")
            if not clean:
                index = root / "index.md"
                return index if index.is_file() else None
        else:
            clean = clean.lstrip("/")
        try:
            route = (root / clean).resolve()
        except (OSError, ValueError):
            return None
    else:
        try:
            route = (base / clean).resolve()
        except (OSError, ValueError):
            return None
    try:
        route.relative_to(root.resolve())
    except ValueError:
        return None
    if route.is_file():
        return route
    if clean.endswith("/"):
        page = route.with_suffix(".md")
        if page.is_file():
            return page
        index = route / "index.md"
        if index.is_file():
            return index
    return None


def _generated_wiki_target(source: Path, root: Path, target: str) -> Path | None:
    clean = target.split("#", 1)[0].split("?", 1)[0].rstrip("/")
    if not clean:
        return source
    base = source.parent
    if clean.startswith(WIKI_BASE_PATH):
        clean = clean.removeprefix(WIKI_BASE_PATH)
        base = root
    if not clean or Path(clean).is_absolute():
        return None
    resolved_root = root.resolve()
    try:
        candidate = (base / clean).resolve()
        candidate.relative_to(resolved_root)
    except (OSError, ValueError):
        return None
    if candidate.is_file():
        return candidate
    try:
        page = (root / f"{clean}.md").resolve()
        page.relative_to(resolved_root)
    except (OSError, ValueError):
        return None
    return page if page.is_file() else None


def check_generated_html_links(repo_root: Path) -> list[Finding]:
    """Reject broken raw-HTML routes and fragments on generated surfaces."""
    findings: list[Finding] = []
    site_base_path = _site_base_path(repo_root)
    for surface, root in (
        ("site", repo_root / "generated/site"),
        ("wiki", repo_root / "generated/wiki"),
    ):
        for path in _scan_markdown(root):
            text = _without_fenced_code(path.read_text(encoding="utf-8"))
            for attribute in find_html_link_attributes(text):
                target = html.unescape(attribute.target)
                if target.startswith(("http://", "https://", "mailto:", "data:")):
                    continue
                target_path = (
                    _generated_site_target(path, root, target, site_base_path)
                    if surface == "site"
                    else _generated_wiki_target(path, root, target)
                )
                if target_path is None:
                    findings.append(
                        Finding(
                            "error",
                            f"{path}: {surface} target does not exist: {target}",
                        )
                    )
                    continue
                if "#" not in target or target_path.suffix != ".md":
                    continue
                fragment = unquote(target.split("#", 1)[1].split("?", 1)[0])
                if fragment and fragment not in _heading_anchors(target_path):
                    findings.append(
                        Finding(
                            "error",
                            f"{path}: {surface} heading fragment does not exist: {target}",
                        )
                    )
    return findings


def check_raw_html_headings(repo_root: Path) -> list[Finding]:
    """Keep heading hierarchy in Markdown where numbering can be validated."""
    findings: list[Finding] = []
    for path in _scan_markdown(repo_root / "docs/content"):
        text = _without_fenced_code(path.read_text(encoding="utf-8"))
        for line_number, line in enumerate(text.splitlines(), start=1):
            if HTML_HEADING_RE.search(line):
                relative = path.relative_to(repo_root)
                if (
                    relative == Path("docs/content/index.md")
                    and line == '<h1 align="center">1. VMx</h1>'
                ):
                    continue
                findings.append(
                    Finding(
                        "error",
                        f"{relative}:{line_number}: raw HTML heading bypasses hierarchy checks",
                    )
                )
    return findings


def check_professional_markdown(repo_root: Path) -> list[Finding]:
    """Reject decorative pass/fail glyphs in maintained public Markdown."""
    findings: list[Finding] = []
    for path in _scan_repo_surface_markdown(repo_root):
        text = _without_fenced_code(path.read_text(encoding="utf-8"))
        for line_number, line in enumerate(text.splitlines(), start=1):
            if DECORATIVE_STATUS_ICON_RE.search(line):
                findings.append(
                    Finding(
                        "error",
                        f"{path.relative_to(repo_root)}:{line_number}: "
                        "decorative status icon in public documentation",
                    )
                )
    return findings


FOOTNOTE_DEFINITION_RE = re.compile(r"^\[\^[^\]\s]+\]:")


def unindented_footnote_paragraphs(markdown: str) -> list[int]:
    """Return the line numbers of paragraphs that lost a footnote's indent.

    GFM continues a footnote definition past a blank line only through lines
    indented by four spaces. An unindented paragraph after a blank line that
    follows a footnote therefore renders outside the footnote.
    """
    found: list[int] = []
    in_footnote = False
    in_fence = False
    after_blank = False
    for number, line in enumerate(markdown.splitlines(), start=1):
        if line.lstrip().startswith(("```", "~~~")):
            in_fence = not in_fence
            after_blank = False
            continue
        if in_fence:
            continue
        if not line.strip():
            after_blank = True
            continue
        if line.startswith("#"):
            in_footnote = False
        elif FOOTNOTE_DEFINITION_RE.match(line):
            in_footnote = True
        elif in_footnote and after_blank and not line.startswith((" ", "\t")):
            found.append(number)
            in_footnote = False
        after_blank = False
    return found


def check_footnote_continuations(repo_root: Path) -> list[Finding]:
    """Reject footnote paragraphs that lost their four-space continuation indent."""
    findings: list[Finding] = []
    for path in _scan_repo_surface_markdown(repo_root):
        text = path.read_text(encoding="utf-8")
        for line_number in unindented_footnote_paragraphs(text):
            findings.append(
                Finding(
                    "error",
                    f"{path.relative_to(repo_root)}:{line_number}: paragraph after a "
                    "footnote definition is not indented by four spaces",
                )
            )
    return findings


def check_historical_audits(repo_root: Path) -> list[Finding]:
    """Keep point-in-time audit reports visibly archival and discoverable."""
    audit_root = repo_root / "docs/audit"
    index = audit_root / "README.md"
    reports = sorted(path for path in _scan_markdown(audit_root) if path != index)
    findings: list[Finding] = []
    if reports and not index.is_file():
        findings.append(Finding("error", "docs/audit/README.md: historical audit index is missing"))
        index_text = ""
    else:
        index_text = index.read_text(encoding="utf-8") if index.is_file() else ""

    for path in reports:
        relative = path.relative_to(repo_root)
        text = path.read_text(encoding="utf-8")
        if HISTORICAL_AUDIT_NOTICE not in "\n".join(text.splitlines()[:12]):
            findings.append(
                Finding(
                    "error",
                    f"{relative}: standardized historical audit notice is missing",
                )
            )
        if f"({path.name})" not in index_text:
            findings.append(
                Finding("error", f"{relative}: report is not listed in docs/audit/README.md")
            )
    return findings


def check_completeness(repo_root: Path) -> list[Finding]:
    manifest = load_manifest(repo_root / "docs/manifest.yaml", repo_root)
    manifest_sources = {section.source for section in manifest.pages()}
    content_sources = {
        path.relative_to(repo_root)
        for path in (repo_root / "docs/content").rglob("*.md")
        if "stylesheets" not in path.parts
    }
    missing = sorted(content_sources - manifest_sources)
    return [
        Finding("error", f"{path}: content file is not listed in docs/manifest.yaml")
        for path in missing
    ]


def check_table_code_pipes(repo_root: Path) -> list[Finding]:
    """Reject a pipe inside a table-cell code span.

    GitHub splits the cell at an unescaped pipe, and the site renderer shows the
    backslash of an escaped one. Write such a cell as ``<code>`` with ``&#124;``.
    """
    findings: list[Finding] = []
    for path in _scan_markdown(repo_root / "docs/content"):
        text = _without_fenced_code(path.read_text(encoding="utf-8"))
        for line_number, line in enumerate(text.splitlines(), start=1):
            if not line.lstrip().startswith("|"):
                continue
            if any("|" in span for span in CODE_SPAN_RE.findall(line)):
                findings.append(
                    Finding(
                        "error",
                        f"{path.relative_to(repo_root)}:{line_number}: table code span "
                        "contains a pipe; use <code> with &#124;",
                    )
                )
    return findings


def check_heading_case(repo_root: Path) -> list[Finding]:
    """Keep docs/content section headings in Title Case."""
    findings: list[Finding] = []
    for path in _scan_markdown(repo_root / "docs/content"):
        text = _without_fenced_code(path.read_text(encoding="utf-8"))
        for line_number, line in enumerate(text.splitlines(), start=1):
            match = ATX_HEADING_RE.match(line)
            if match is None:
                continue
            title = NUMBER_PREFIX_RE.sub("", match.group(2))
            lowercase = [
                word
                for word in HEADING_WORD_RE.findall(title)
                if not word.startswith("`")
                and word.lower().strip("()") not in LOWERCASE_HEADING_WORDS
                and word.lstrip("(")[:1].islower()
            ]
            if lowercase:
                findings.append(
                    Finding(
                        "error",
                        f"{path.relative_to(repo_root)}:{line_number}: heading is not in "
                        f"Title Case: {', '.join(lowercase)}",
                    )
                )
    return findings


def check_heading_numbers(repo_root: Path) -> list[Finding]:
    manifest = load_manifest(repo_root / "docs/manifest.yaml", repo_root)
    findings: list[Finding] = []
    for section in manifest.pages():
        assert section.source is not None
        path = repo_root / section.source
        text = path.read_text(encoding="utf-8")
        expected_markdown = f"# {section.label}"
        if section.source == Path("docs/content/index.md"):
            first_heading = next(
                (
                    line.strip()
                    for line in text.splitlines()
                    if line.startswith("# ") or HTML_HEADING_RE.search(line)
                ),
                "",
            )
            expected_heading = f'<h1 align="center">{section.label}</h1>'
        else:
            first_heading = MD_ESCAPE_RE.sub(r"\1", text.splitlines()[0].strip())
            expected_heading = expected_markdown
        if first_heading != expected_heading:
            findings.append(
                Finding(
                    "error",
                    f"{section.source}: expected H1 {expected_heading!r}, found {first_heading!r}",
                )
            )
        findings.extend(_check_descendant_heading_numbers(text, section.number, section.source))
    for relative_path in STANDALONE_NUMBERED_DOCS:
        path = repo_root / relative_path
        findings.extend(
            _check_descendant_heading_numbers(path.read_text(encoding="utf-8"), None, relative_path)
        )
    return findings


def _check_descendant_heading_numbers(
    markdown: str, page_number: str | None, path: Path
) -> list[Finding]:
    """Validate baked H2-H6 numbering while ignoring fenced examples."""
    findings: list[Finding] = []
    counters = [0, 0, 0, 0, 0]

    for line_number, line in enumerate(_without_fenced_code(markdown).splitlines(), start=1):
        match = ATX_HEADING_RE.match(line)
        if match is None:
            continue
        level = len(match.group(1))
        depth = level - 2
        if depth > 0 and counters[depth - 1] == 0:
            findings.append(
                Finding(
                    "error",
                    f"{path}:{line_number}: H{level} skips its H{level - 1} parent",
                )
            )
            continue

        counters[depth] += 1
        for index in range(depth + 1, len(counters)):
            counters[index] = 0
        page_prefix = f"{page_number}." if page_number else ""
        expected_number = (
            page_prefix + ".".join(str(value) for value in counters[: depth + 1]) + "."
        )
        title = match.group(2)
        actual = NUMBER_PREFIX_RE.match(title)
        if (
            actual is None
            or actual.group(1) != expected_number.removesuffix(".")
            or actual.group(2) != "."
        ):
            findings.append(
                Finding(
                    "error",
                    f"{path}:{line_number}: expected heading number {expected_number!r}",
                )
            )

    return findings


def check_placeholders(repo_root: Path) -> list[Finding]:
    findings: list[Finding] = []
    for root in (
        repo_root / "docs/content",
        repo_root / "generated/site",
        repo_root / "generated/wiki",
    ):
        for path in _scan_markdown(root):
            text = path.read_text(encoding="utf-8")
            for line_number, line in enumerate(text.splitlines(), start=1):
                if PLACEHOLDER_RE.search(line):
                    findings.append(
                        Finding("error", f"{path}:{line_number}: placeholder text leaked")
                    )
    return findings


def _snippet_source(repo_root: Path, rel: str, region: str | None) -> tuple[str | None, str]:
    """Return (text, problem) for a checked-snippet source or one named region of it.

    A region is every line strictly between ``docs-snippet:start <name>`` and
    ``docs-snippet:end <name>``. A source may split one region into several
    start/end pairs, for example around a namespace line the page leaves out;
    the parts are joined in order. The result is dedented as a whole.
    """
    path = repo_root / rel
    if not path.is_file():
        return None, f"source {rel} does not exist"
    text = path.read_text(encoding="utf-8")
    if region is None:
        return text, ""
    start = re.compile(rf"docs-snippet:start {re.escape(region)}(?![\w-])")
    end = re.compile(rf"docs-snippet:end {re.escape(region)}(?![\w-])")
    parts: list[str] = []
    inside: int | None = None
    for number, line in enumerate(text.splitlines()):
        if start.search(line):
            if inside is not None:
                return None, f"source {rel} opens {region!r} again before closing it"
            inside = number
        elif end.search(line):
            if inside is None:
                return None, f"source {rel} closes {region!r} before opening it"
            inside = None
        elif inside is not None:
            parts.append(line)
    if inside is not None:
        return None, f"source {rel} never closes {region!r}"
    if not start.search(text):
        return None, f"source {rel} has no docs-snippet:start/end pair for {region!r}"
    return textwrap.dedent("\n".join(parts)).rstrip("\n") + "\n", ""


def check_checked_snippets(repo_root: Path) -> list[Finding]:
    """Every `<!-- checked-snippet: path[#region] -->` fence equals its checked source.

    The source is a file that a test suite or build compiles and runs, so the page
    cannot show a stale copy. Generated site and wiki pages carry the same fence and
    are checked the same way, as are the READMEs the registries publish
    (`checked_snippet_pages`). A fence may be indented as CommonMark allows, also
    inside a list item; its indentation is removed before the comparison.
    """
    findings: list[Finding] = []
    for page in checked_snippet_pages(repo_root):
        for line, rel, region, _, body in checked_snippets(page.read_text(encoding="utf-8")):
            where = f"{page}:{line}"
            if body is None:
                findings.append(Finding("error", f"{where}: checked snippet has no fence"))
                continue
            source, problem = _snippet_source(repo_root, rel, region)
            if source is None:
                findings.append(Finding("error", f"{where}: {problem}"))
            elif body != source:
                label = f"{rel}#{region}" if region else rel
                findings.append(
                    Finding("error", f"{where}: fence differs from checked source {label}")
                )
    return findings


def check(repo_root: Path) -> list[Finding]:
    build_docs.build(site=True, wiki=True, check=True, repo_root=repo_root)
    findings: list[Finding] = []
    findings.extend(check_project_opening(repo_root))
    findings.extend(check_package_versions(repo_root))
    findings.extend(check_self_containment(repo_root))
    findings.extend(check_canonical_links(repo_root))
    findings.extend(check_package_readme_links(repo_root))
    findings.extend(check_generated_wiki_links(repo_root))
    findings.extend(check_generated_wiki_tabs(repo_root))
    findings.extend(check_generated_html_links(repo_root))
    findings.extend(check_raw_html_headings(repo_root))
    findings.extend(check_professional_markdown(repo_root))
    findings.extend(check_footnote_continuations(repo_root))
    findings.extend(check_historical_audits(repo_root))
    findings.extend(check_completeness(repo_root))
    findings.extend(check_heading_numbers(repo_root))
    findings.extend(check_heading_case(repo_root))
    findings.extend(check_table_code_pipes(repo_root))
    findings.extend(check_placeholders(repo_root))
    findings.extend(check_checked_snippets(repo_root))
    findings.extend(Finding("error", problem) for problem in naming.check(repo_root))
    return findings


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default=".")
    args = parser.parse_args()
    findings = check(Path(args.root).resolve())
    for finding in findings:
        print(f"{finding.severity.upper()}: {finding.message}")
    return 1 if findings else 0


if __name__ == "__main__":
    raise SystemExit(main())
