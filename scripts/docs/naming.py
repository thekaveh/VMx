"""Cross-flavor naming tables: one YAML source, rendered tables, symbol check.

docs/naming.yaml lists each concept with its cell in all five flavors. This
module renders the tables between the naming-table markers of
docs/content/flavors/cross-language-naming.md, and checks that every symbol
in a cell's code spans exists in that flavor's public API: the C#, Python and
TypeScript API listings, and the public declarations of the Swift and Rust
sources (those flavors track no symbol listing).
"""

from __future__ import annotations

import argparse
import re
from collections.abc import Iterable
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
SOURCE = Path("docs/naming.yaml")
PAGE = Path("docs/content/flavors/cross-language-naming.md")
FLAVORS = ("csharp", "python", "typescript", "swift", "rust")
HEADERS = {
    "7.7.1": ("Concept", "C#", "Python", "TypeScript", "Swift", "Rust"),
    "7.7.2": ("Concept", "C#", "Python", "TypeScript", "Swift", "Rust"),
    "7.7.3": ("Concept", "C#", "Python", "TypeScript", "Swift", "Rust"),
}
CODE_SPAN_RE = re.compile(r"`([^`]+)`")
IDENTIFIER_RE = re.compile(r"^[A-Za-z_]\w*$")
SWIFT_PUBLIC_RE = re.compile(r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:public|open)\s")
RUST_PUBLIC_RE = re.compile(r"^\s*pub\s")


def start_marker(table: str) -> str:
    return f"<!-- naming-table:start {table} -->"


def end_marker(table: str) -> str:
    return f"<!-- naming-table:end {table} -->"


def load_entries(repo_root: Path = REPO_ROOT) -> list[dict[str, object]]:
    entries = yaml.safe_load((repo_root / SOURCE).read_text(encoding="utf-8"))
    if not isinstance(entries, list):
        raise ValueError(f"{SOURCE}: expected a list of entries")
    for entry in entries:
        missing = [key for key in ("concept", "table", *FLAVORS) if key not in entry]
        if missing:
            raise ValueError(f"{SOURCE}: {entry.get('concept')!r} lacks {', '.join(missing)}")
        if entry["table"] not in HEADERS:
            raise ValueError(
                f"{SOURCE}: {entry['concept']!r} names unknown table {entry['table']!r}"
            )
    return entries


def render_table(entries: Iterable[dict[str, object]], table: str) -> str:
    header = list(HEADERS[table])
    rows = [
        [str(entry["concept"]), *(str(entry[flavor]) for flavor in FLAVORS)]
        for entry in entries
        if entry["table"] == table
    ]
    widths = [max(3, *(len(row[k]) for row in [header, *rows])) for k in range(len(header))]

    def line(cells: list[str]) -> str:
        return "| " + " | ".join(cell.ljust(widths[k]) for k, cell in enumerate(cells)) + " |"

    separator = "| " + " | ".join("-" * width for width in widths) + " |"
    return "\n".join([line(header), separator, *(line(row) for row in rows)])


def _marked_block(text: str, table: str) -> tuple[int, int] | None:
    start = text.find(start_marker(table))
    end = text.find(end_marker(table))
    if start == -1 or end == -1 or end < start:
        return None
    return start + len(start_marker(table)), end


def write_tables(repo_root: Path = REPO_ROOT) -> None:
    entries = load_entries(repo_root)
    text = (repo_root / PAGE).read_text(encoding="utf-8")
    for table in HEADERS:
        span = _marked_block(text, table)
        if span is None:
            raise ValueError(f"{PAGE}: no markers for table {table}")
        text = text[: span[0]] + "\n\n" + render_table(entries, table) + "\n\n" + text[span[1] :]
    (repo_root / PAGE).write_text(text, encoding="utf-8")


def symbols(cell: str) -> list[str]:
    names: list[str] = []
    for span in CODE_SPAN_RE.findall(cell):
        head = re.split(r"[(<\[ ]", span, maxsplit=1)[0]
        names.extend(part for part in re.split(r"\.|::", head) if IDENTIFIER_RE.match(part))
    return names


def _public_declarations(paths: Iterable[Path], start: re.Pattern[str]) -> str:
    kept: list[str] = []
    for path in paths:
        depth = 0
        for line in path.read_text(encoding="utf-8").splitlines():
            if depth > 0 or start.match(line):
                kept.append(line)
                depth = max(0, depth + line.count("(") - line.count(")"))
    return "\n".join(kept)


def public_api(repo_root: Path = REPO_ROOT) -> dict[str, str]:
    def read(paths: Iterable[Path]) -> str:
        return "\n".join(path.read_text(encoding="utf-8") for path in paths)

    csharp = sorted(repo_root.glob("langs/csharp/src/*/PublicAPI.*.txt"))
    csharp += sorted(repo_root.glob("langs/csharp/src/*/PublicAPI/*/PublicAPI.*.txt"))
    return {
        "csharp": read(csharp),
        "python": read([repo_root / "langs/python/api/vmx.api.txt"]),
        "typescript": read([repo_root / "langs/typescript/api/vmx.api.txt"]),
        "swift": _public_declarations(
            sorted(repo_root.glob("langs/swift/Sources/**/*.swift")), SWIFT_PUBLIC_RE
        ),
        "rust": _public_declarations(
            sorted(repo_root.glob("langs/rust/src/**/*.rs")), RUST_PUBLIC_RE
        ),
    }


def check(repo_root: Path = REPO_ROOT) -> list[str]:
    """Return one message per stale table or missing symbol."""
    entries = load_entries(repo_root)
    text = (repo_root / PAGE).read_text(encoding="utf-8")
    problems: list[str] = []
    for table in HEADERS:
        span = _marked_block(text, table)
        if span is None:
            problems.append(f"{PAGE}: no naming-table markers for {table}")
        elif text[span[0] : span[1]].strip() != render_table(entries, table):
            problems.append(
                f"{PAGE}: table {table} differs from {SOURCE}; "
                "run `python -m scripts.docs.naming --write`"
            )
    api = public_api(repo_root)
    for entry in entries:
        no_symbols = entry.get("no_symbols", [])
        skipped = set(no_symbols) if isinstance(no_symbols, list) else set()
        for flavor in FLAVORS:
            if flavor in skipped:
                continue
            for name in symbols(str(entry[flavor])):
                if not re.search(rf"(?<!\w){re.escape(name)}(?!\w)", api[flavor]):
                    problems.append(
                        f"{SOURCE}: {entry['concept']} / {flavor}: `{name}` "
                        "is not in the public API"
                    )
    return problems


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="rewrite the marked tables")
    args = parser.parse_args()
    if args.write:
        write_tables()
    problems = check()
    for problem in problems:
        print(problem)
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
