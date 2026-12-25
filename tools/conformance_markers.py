"""Conformance-ID vocabulary shared by the coverage checker and its reusers.

The conformance checkers agree on this module: the catalog parsers for the
`### XXX-NNN` headings and the `> Exemptions:` lines of `spec/12-conformance.md`,
the marker patterns for each flavor's test source, comment masking, and the
per-text marker readers. The directory scrapers and the coverage report stay in
`check-conformance-coverage.py`.

Tools import it by name. The name has no hyphen, so no tool loads another tool's
script by file path.
"""

import re
from collections.abc import Iterator
from pathlib import Path

ID_PATTERN = re.compile(r"\b([A-Z]{3,6})-(\d{3})\b")
_HEADING_PREFIX = "### "

# Scenario-contract prefixes that catalog assertions for EXAMPLE APPS rather
# than the language-neutral library. Their tests live under `examples/<lang>/...`
# instead of `langs/<lang>/tests/conformance/`, so the library-conformance
# scraper would always report them as missing. We exclude them from the catalog
# the per-flavor scraper compares against. The IDs still appear in
# `spec/12-conformance.md` (one ### heading per scenario) for documentation +
# cross-flavor parity; example-app suites cover them separately.
#
# This set is the single source of the scenario prefixes. The checkers that need
# the scenario IDs read them through `parse_scenario_ids`. Do not copy the list
# elsewhere.
SCENARIO_PREFIXES: frozenset[str] = frozenset({"THEME"})


def _heading_ids(catalog_path: Path) -> Iterator[tuple[str, str]]:
    """Yield (prefix, ID) for every XXX-NNN named on a ### heading line, in order."""
    for raw_line in catalog_path.read_text(encoding="utf-8").splitlines():
        if not raw_line.startswith(_HEADING_PREFIX):
            continue
        for match in ID_PATTERN.finditer(raw_line):
            yield match.group(1), f"{match.group(1)}-{match.group(2)}"


def parse_catalog_ids(catalog_path: Path) -> set[str]:
    """Return the set of XXX-NNN IDs declared as ### test headings in the catalog.

    We deliberately limit parsing to lines that start with `### ` so that
    references inside body prose (and the "Identifier prefixes" table) are
    ignored. The catalog's convention is one ### heading per test.

    IDs whose prefix matches a scenario-contract family (see
    `SCENARIO_PREFIXES`) are EXCLUDED — those live in example-app test trees,
    not `langs/<lang>/tests/conformance/`, and would otherwise show up as
    permanent gaps in cross-flavor coverage.
    """
    return {
        catalog_id
        for prefix, catalog_id in _heading_ids(catalog_path)
        if prefix not in SCENARIO_PREFIXES
    }


# Flavor names of a `> Exemptions:` line, in the order the line lists them, with
# the flavor keys of the checkers.
EXEMPTION_FLAVORS = {
    "C#": "csharp",
    "Python": "python",
    "TypeScript": "typescript",
    "Swift": "swift",
    "Rust": "rust",
}
# Catalog section 2.1 defines the kinds.
EXEMPTION_KINDS = ("structural", "single-thread", "not-applicable", "variant", "debug-only")

_EXEMPTION_LINE = re.compile(r"> Exemptions: (.+)\.")
# Any line meant as an exemption line, so that a misspelled one is a problem and
# not silent prose.
_EXEMPTION_LIKE = re.compile(r"\s*(?:>\s*exemptions?\b|exemptions?\s*:)", re.IGNORECASE)
_THEMATIC_BREAK = re.compile(r"_{3,}")


def _parse_exemption_line(text: str) -> dict[str, tuple[str, ...]]:
    match = _EXEMPTION_LINE.fullmatch(text)
    if match is None:
        raise ValueError(
            "the exemption line does not have the form "
            "`> Exemptions: <Flavor> <kind>[, <kind>]; <Flavor> <kind>.`"
        )
    order = list(EXEMPTION_FLAVORS)
    exemptions: dict[str, tuple[str, ...]] = {}
    last = -1
    for part in match.group(1).split("; "):
        flavor, _, kind_list = part.partition(" ")
        if flavor not in EXEMPTION_FLAVORS:
            raise ValueError(f"unknown flavor {flavor!r} in the exemption line")
        if order.index(flavor) <= last:
            raise ValueError(
                f"flavor {flavor} is repeated or out of order in the exemption line; "
                f"the order is {', '.join(order)}"
            )
        last = order.index(flavor)
        kinds = tuple(kind_list.split(", "))
        for kind in kinds:
            if kind not in EXEMPTION_KINDS:
                raise ValueError(f"unknown exemption kind {kind!r} for {flavor}")
        if len(set(kinds)) < len(kinds):
            raise ValueError(f"the exemption line repeats a kind for {flavor}")
        exemptions[EXEMPTION_FLAVORS[flavor]] = kinds
    return exemptions


def scan_catalog_exemptions(
    lines: list[str],
) -> tuple[dict[str, dict[str, tuple[str, ...]]], list[tuple[int, str]]]:
    """Return the exemptions per catalog ID, and each bad exemption line.

    The first value maps an ID to ``{flavor key: kinds}``. The second lists
    ``(line number, message)``. An exemption line is the last text of its `###`
    entry; only a thematic break may follow it. Fenced blocks are not read, and
    trailing spaces do not matter.
    """
    exemptions: dict[str, dict[str, tuple[str, ...]]] = {}
    problems: list[tuple[int, str]] = []
    entry: str | None = None
    has_line = fenced = False
    for number, raw_line in enumerate(lines, start=1):
        text = raw_line.rstrip()
        if text.lstrip().startswith("```"):
            fenced = not fenced
        elif fenced:
            continue
        elif text.startswith("#"):
            match = ID_PATTERN.search(text) if text.startswith(_HEADING_PREFIX) else None
            entry = match.group(0) if match else None
            has_line = False
            continue
        if not text or _THEMATIC_BREAK.fullmatch(text):
            continue
        is_exemption = _EXEMPTION_LIKE.match(text) is not None
        if has_line:
            what = "a second exemption line" if is_exemption else "text after its exemption line"
            problems.append((number, f"{entry} has {what}"))
            has_line = False
        elif is_exemption and entry is None:
            problems.append((number, "exemption line outside a catalog entry"))
        elif is_exemption and entry is not None:
            has_line = True
            try:
                exemptions[entry] = _parse_exemption_line(text)
            except ValueError as error:
                problems.append((number, f"{entry}: {error}"))
    return exemptions, problems


def parse_catalog_exemptions(catalog_path: Path) -> dict[str, dict[str, tuple[str, ...]]]:
    """Return ``{ID: {flavor key: kinds}}`` from the catalog's `> Exemptions:` lines.

    Raises ValueError with the path and line number of the first bad line.
    """
    lines = catalog_path.read_text(encoding="utf-8").splitlines()
    exemptions, problems = scan_catalog_exemptions(lines)
    if problems:
        number, message = problems[0]
        raise ValueError(f"{catalog_path}:{number}: {message}")
    return exemptions


def parse_scenario_ids(catalog_path: Path) -> set[str]:
    """Return the scenario-contract IDs (see `SCENARIO_PREFIXES`) on ### headings.

    These are the complement of `parse_catalog_ids`: the example-app THEME IDs
    that the flagship suites must cover.
    """
    return {
        catalog_id
        for prefix, catalog_id in _heading_ids(catalog_path)
        if prefix in SCENARIO_PREFIXES
    }


def find_duplicate_catalog_ids(catalog_path: Path) -> list[str]:
    """Return catalog IDs declared by more than one ### heading, sorted.

    `parse_catalog_ids` returns a set, so a duplicated heading would otherwise
    disappear silently; each ID must name exactly one test.
    """
    seen: set[str] = set()
    duplicates: set[str] = set()
    for raw_line in catalog_path.read_text(encoding="utf-8").splitlines():
        if not raw_line.startswith(_HEADING_PREFIX):
            continue
        for match in ID_PATTERN.finditer(raw_line):
            catalog_id = f"{match.group(1)}-{match.group(2)}"
            if catalog_id in seen:
                duplicates.add(catalog_id)
            seen.add(catalog_id)
    return sorted(duplicates)


PY_MARK_PATTERN = re.compile(
    r'@pytest\.mark\.conformance\(\s*["\']([A-Z]{3,6}-\d{3})["\']\s*(?:,[\s\S]*?)?\)',
    re.DOTALL,
)
CS_TRAIT_PATTERN = re.compile(
    r'\[[^\[\]]*?Trait\(\s*"Conformance"\s*,\s*"([A-Z]{3,6}-\d{3})"\s*\)',
)
# TypeScript: `describe("XXX-NNN", ...)` — the ID is the entire describe label.
TS_DESCRIBE_PATTERN = re.compile(
    r'describe\(\s*["\']([A-Z]{3,6}-\d{3})["\']\s*,',
)

# Matches C-style block comments (/* ... */), including multi-line ones.
BLOCK_COMMENT_RE = re.compile(r"/\*.*?\*/", re.DOTALL)

# Swift: doc-comment or line-comment where the ID is the first token after the
# comment opener, followed on the same line by an em dash (—).  The marker
# convention used throughout langs/swift/Tests/**/*.swift is:
#
#   /// LIFE-001 — description
#   /// LIFE-013 (group path) — description   (parenthetical before the dash is OK)
#
# The em dash is required to distinguish intentional markers from in-comment
# mentions of IDs that are NOT claimed, e.g.:
#
#   /// LIFE-011 (table matches `lifecycle-transitions.json`) is NOT   ← no dash
#
# This also excludes:
#
#   // Claimed IDs: LIFE-001..007   (text before the ID, not the first token)
#   // and LIFE-011 are NOT claimed  (text before the ID)
#   // ── section header (COMP-025)  (decorator chars before the ID)
#
# Note: unlike the other scrapers, comment-form markers ARE valid for Swift —
# the doc-comment IS the marker, so no comment-suppression filtering is applied
# beyond the em-dash convention above.
SWIFT_COMMENT_MARKER_PATTERN = re.compile(r"(?m)^[ \t]*///?[ \t]+([A-Z]{3,6}-\d{3})\b[^\n—]*—")

# Rust follows the Swift-style doc-comment convention in
# `langs/rust/tests/conformance/**/*.rs`:
#
#   /// LIFE-001 — description
#   #[test]
#   fn life_001_constructs() { ... }
#
# Markers must attach to a Rust test function so prose-only comments are not
# counted as conformance coverage.
RUST_COMMENT_MARKER_PATTERN = re.compile(r"(?m)^[ \t]*///[ \t]+([A-Z]{3,6}-\d{3})\b[^\n—]*—")
RUST_TEST_FN_PATTERN = re.compile(
    r"^(?:pub(?:\s*\([^)]*\))?\s+)?fn(?:\s+([A-Za-z_][A-Za-z0-9_]*)|\s*$)"
)

# Prefixes that look like conformance IDs but are NOT — e.g. `VMX-002` is an
# audit finding-id, which Swift test files legitimately reference in doc comments
# (`/// VMX-002 regression — ...`). They must not be mistaken for conformance markers.
NON_CONFORMANCE_PREFIXES = frozenset({"VMX"})


def python_marker_ids(text: str) -> set[str]:
    """Return the Python conformance IDs in one test file's text.

    Markers after # on the same line do not count.
    """
    ids: set[str] = set()
    for match in PY_MARK_PATTERN.finditer(text):
        # Slice from the most-recent newline (or BOF) up to the match start.
        # If a # appears in that prefix the decorator is inside a line comment.
        line_start = text.rfind("\n", 0, match.start()) + 1
        if (
            "#" not in text[line_start : match.start()]
            and match.group(1).split("-", 1)[0] not in NON_CONFORMANCE_PREFIXES
        ):
            ids.add(match.group(1))
    return ids


def csharp_marker_ids(text: str) -> set[str]:
    """Return the C# conformance IDs in one source file's text.

    Markers inside /* */ blocks or after // on a line do not count.
    """
    ids: set[str] = set()
    # Remove block comments first so their contents never reach the pattern.
    cleaned = BLOCK_COMMENT_RE.sub("", text)
    for match in CS_TRAIT_PATTERN.finditer(cleaned):
        line_start = cleaned.rfind("\n", 0, match.start()) + 1
        if (
            "//" not in cleaned[line_start : match.start()]
            and match.group(1).split("-", 1)[0] not in NON_CONFORMANCE_PREFIXES
        ):
            ids.add(match.group(1))
    return ids


def typescript_marker_ids(text: str) -> set[str]:
    """Return the TypeScript conformance IDs in one test file's text.

    Markers inside /* */ blocks or after // on a line do not count.
    """
    ids: set[str] = set()
    # Remove block comments first so their contents never reach the pattern.
    cleaned = BLOCK_COMMENT_RE.sub("", text)
    for match in TS_DESCRIBE_PATTERN.finditer(cleaned):
        line_start = cleaned.rfind("\n", 0, match.start()) + 1
        if (
            "//" not in cleaned[line_start : match.start()]
            and match.group(1).split("-", 1)[0] not in NON_CONFORMANCE_PREFIXES
        ):
            ids.add(match.group(1))
    return ids


def swift_attached_test_name(lines: list[str], marker_index: int) -> str | None:
    """Return the name of the test function a Swift marker attaches to, or None.

    A marker attaches when only comment or attribute lines lie between it and a
    ``func test...`` declaration.
    """
    for line in lines[marker_index + 1 :]:
        stripped = line.strip()
        if stripped.startswith("func test"):
            # `\w*` (not `\w+`) so a bare `func test()` still yields a name.
            match = re.match(r"func (test\w*)", stripped)
            assert match is not None  # startswith("func test") guarantees a match
            return match.group(1)
        if stripped.startswith("//") or stripped.startswith("@"):
            continue
        return None
    return None


def swift_marker_attaches_to_test(lines: list[str], marker_index: int) -> bool:
    """Return True when a Swift marker is part of a test function doc block."""
    return swift_attached_test_name(lines, marker_index) is not None


def mask_rust_non_code(text: str) -> str:
    """Blank Rust block comments and strings while preserving lines.

    Line comments stay intact because ``///`` is the intentional marker syntax.
    Rust block comments can nest, so the C-style comment regex used by other
    scrapers is insufficient here.
    """
    masked = list(text)

    def blank(start: int, end: int) -> None:
        for position in range(start, end):
            if masked[position] not in "\r\n":
                masked[position] = " "

    index = 0
    while index < len(text):
        if text.startswith("//", index):
            newline = text.find("\n", index)
            index = len(text) if newline == -1 else newline + 1
            continue

        if text.startswith("/*", index):
            depth = 1
            end = index + 2
            while end < len(text) and depth:
                if text.startswith("/*", end):
                    depth += 1
                    end += 2
                elif text.startswith("*/", end):
                    depth -= 1
                    end += 2
                else:
                    end += 1
            blank(index, end)
            index = end
            continue

        if text[index] == "r":
            delimiter = index + 1
            while delimiter < len(text) and text[delimiter] == "#":
                delimiter += 1
            if delimiter < len(text) and text[delimiter] == '"':
                hashes = text[index + 1 : delimiter]
                terminator = '"' + hashes
                closing = text.find(terminator, delimiter + 1)
                end = len(text) if closing == -1 else closing + len(terminator)
                blank(index, end)
                index = end
                continue

        if text[index] == '"':
            end = index + 1
            escaped = False
            while end < len(text):
                character = text[end]
                end += 1
                if escaped:
                    escaped = False
                elif character == "\\":
                    escaped = True
                elif character == '"':
                    break
            blank(index, end)
            index = end
            continue

        if text.startswith("'\"'", index):
            blank(index, index + 3)
            index += 3
            continue

        index += 1

    return "".join(masked)


def mask_swift_block_comments(text: str) -> str:
    """Blank the text of Swift block comments, keeping every line break.

    Swift block comments nest, so ``/* outer /* inner */`` is still open until
    a second ``*/`` closes it. Line comments are left intact, because ``///`` is
    the marker syntax. String literals are not tracked.
    """
    masked = list(text)
    depth = 0
    index = 0
    while index < len(text):
        if depth == 0 and text.startswith("//", index):
            newline = text.find("\n", index)
            index = len(text) if newline == -1 else newline
            continue
        if text.startswith("/*", index):
            depth += 1
            width = 2
        elif depth and text.startswith("*/", index):
            depth -= 1
            width = 2
        else:
            width = 1
        if depth or width == 2:
            for position in range(index, index + width):
                if masked[position] != "\n":
                    masked[position] = " "
        index += width
    return "".join(masked)


def rust_marker_attaches_to_test(lines: list[str], marker_index: int) -> bool:
    """Return True when a Rust marker is part of a #[test] function doc block."""
    saw_test_attribute = False
    for index, line in enumerate(lines[marker_index + 1 :], start=marker_index + 1):
        stripped = line.strip()
        if stripped == "#[test]":
            saw_test_attribute = True
            continue
        if saw_test_attribute:
            match = RUST_TEST_FN_PATTERN.match(stripped)
            if match is not None:
                if match.group(1) is not None:
                    return True
                for continuation in lines[index + 1 :]:
                    continued = continuation.strip()
                    if not continued or continued.startswith("//"):
                        continue
                    return re.match(r"[A-Za-z_][A-Za-z0-9_]*\s*\(", continued) is not None
        if stripped.startswith("///") or stripped.startswith("#["):
            continue
        return False
    return False
