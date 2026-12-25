#!/usr/bin/env python3
"""Report public TypeScript and Swift types that have no attached doc comment."""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCES = {
    "typescript": (ROOT / "langs/typescript/src", "*.ts"),
    "swift": (ROOT / "langs/swift/Sources/VMx", "*.swift"),
}
DECLARATION = {
    "typescript": re.compile(r"^export (?:abstract )?class (?P<name>\w+)"),
    "swift": re.compile(
        r"^(?:@\w+(?:\([^)]*\))?\s+)*(?:public|open)\s+(?:final\s+)?"
        r"(?:class|struct|enum|protocol|actor)\s+(?P<name>\w+)"
    ),
}


def has_doc_comment(lines: list[str], index: int, flavor: str) -> bool:
    """True when the line before ``index``, past attribute lines, ends a doc comment."""

    previous = index - 1
    while previous >= 0 and lines[previous].strip().startswith("@"):
        previous -= 1
    if previous < 0:
        return False
    text = lines[previous].strip()
    if flavor != "typescript":
        return text.startswith("///")
    if not text.endswith("*/"):
        return False
    # Walk up to the line that opens this block comment. Only `/**` opens a doc comment.
    start = previous
    while start >= 0 and "/*" not in lines[start]:
        start -= 1
    opener = lines[start].strip() if start >= 0 else ""
    return opener.startswith("/**") and not opener.startswith("/**/")


def missing_doc_comments(source: str, flavor: str) -> list[tuple[int, str]]:
    """Return (line, type name) for each public type without a doc comment."""

    lines = source.splitlines()
    found = []
    for index, line in enumerate(lines):
        match = DECLARATION[flavor].match(line)
        if match and not has_doc_comment(lines, index, flavor):
            found.append((index + 1, match.group("name")))
    return found


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--flavor", required=True, choices=sorted(SOURCES))
    flavor = parser.parse_args(argv).flavor
    root, pattern = SOURCES[flavor]
    missing = [
        f"{path.relative_to(ROOT)}:{line}: {name} has no doc comment"
        for path in sorted(root.rglob(pattern))
        for line, name in missing_doc_comments(path.read_text(encoding="utf-8"), flavor)
    ]
    print("\n".join(missing) if missing else f"Every public {flavor} type has a doc comment.")
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main())
