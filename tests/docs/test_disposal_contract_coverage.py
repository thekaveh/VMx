"""Keep the Disposal Contract coverage table in step with the conformance catalog."""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CATALOG = ROOT / "spec" / "12-conformance.md"
PAGE = ROOT / "docs" / "content" / "primitives" / "disposal-contract.md"

_HEADING = re.compile(r"(?m)^### ([A-Z]+-\d{3})\b(.*)$")
_RANGE = re.compile(r"([A-Z]+)-(\d{3})`?\.\.`?(?:[A-Z]+-)?(\d{3})")
_DISPOSAL = re.compile(r"dispos", re.IGNORECASE)


def _catalog_blocks(catalog: str) -> dict[str, tuple[str, str]]:
    """Map each catalog ID to (title, block); a block runs to the next section."""
    parts = _HEADING.split(catalog)
    blocks: dict[str, tuple[str, str]] = {}
    for i in range(1, len(parts), 3):
        title = parts[i + 1]
        body = re.split(r"(?m)^## ", parts[i + 2])[0]
        blocks[parts[i]] = (title, title + body)
    return blocks


def _ids(text: str) -> set[str]:
    """Every ID in the text, with ranges such as `COL-024..031` expanded."""
    found = set(re.findall(r"\b[A-Z]+-\d{3}\b", text))
    for prefix, low, high in _RANGE.findall(text):
        found.update(f"{prefix}-{n:03d}" for n in range(int(low), int(high) + 1))
    return found


def _coverage_table(page: str) -> tuple[str, list[str]]:
    """Return the fourth header cell and the fourth cell of each §6.8.2 row."""
    section = page.split("## 6.8.2")[1].split("## 6.8.3")[0]
    rows = [line for line in section.splitlines() if line.startswith("|")]
    header = rows[0].split("|")[4].strip()
    cells = [row.split("|")[4] for row in rows[2:]]
    return header, cells


def missing_disposal_ids(catalog: str, page: str) -> list[str]:
    """Catalog IDs with "dispos" in their title that the page does not mention."""
    on_page = _ids(page)
    return sorted(
        key
        for key, (title, _) in _catalog_blocks(catalog).items()
        if _DISPOSAL.search(title) and key not in on_page
    )


def unrelated_cited_ids(catalog: str, page: str) -> list[str]:
    """Detailed-coverage IDs whose block does not mention disposal.

    A coverage column whose header contains "related" may list related tests,
    so it is not checked.
    """
    header, cells = _coverage_table(page)
    if "related" in header.lower():
        return []
    blocks = _catalog_blocks(catalog)
    cited: set[str] = set()
    for cell in cells:
        cited |= _ids(cell)
    return sorted(key for key in cited if key not in blocks or not _DISPOSAL.search(blocks[key][1]))


def test_every_disposal_titled_catalog_id_appears_on_the_page() -> None:
    catalog = CATALOG.read_text(encoding="utf-8")
    page = PAGE.read_text(encoding="utf-8")

    assert missing_disposal_ids(catalog, page) == []


def test_detailed_coverage_ids_test_disposal() -> None:
    catalog = CATALOG.read_text(encoding="utf-8")
    page = PAGE.read_text(encoding="utf-8")

    assert unrelated_cited_ids(catalog, page) == []


def test_coverage_check_flags_a_non_disposal_id_and_a_missing_disposal_id() -> None:
    catalog = (
        "### AAA-001 — Paging loads the next token\n\nBody.\n\n"
        "### AAA-002 — Disposal stops the source\n\nBody.\n\n"
        "### AAA-003 — Disposal makes the helper inert\n\nBody.\n\n"
        "## 2. Next section\n"
    )
    page = (
        "## 6.8.2. Families\n\n"
        "| Family | Surfaces | ID | Detailed coverage |\n"
        "| --- | --- | --- | --- |\n"
        "| Paging | Pager | `DISP-001` | `AAA-001`, `AAA-002` |\n\n"
        "## 6.8.3. Ownership\n"
    )

    assert unrelated_cited_ids(catalog, page) == ["AAA-001"]
    assert missing_disposal_ids(catalog, page) == ["AAA-003"]


def test_related_coverage_column_may_cite_non_disposal_ids() -> None:
    catalog = "### AAA-001 — Cancellation restores idle\n\nBody.\n\n## 2. Next\n"
    page = (
        "## 6.8.2. Families\n\n"
        "| Family | Surfaces | ID | Detailed and related coverage |\n"
        "| --- | --- | --- | --- |\n"
        "| Async | Loads | `DISP-001` | `AAA-001` |\n\n"
        "## 6.8.3. Ownership\n"
    )

    assert unrelated_cited_ids(catalog, page) == []
