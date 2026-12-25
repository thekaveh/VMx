#!/usr/bin/env python3
"""Fail when a Swift test seam named ``...ForTesting`` is outside ``#if DEBUG``.

The Swift library keeps its test-only seams out of release builds: every
member whose name contains ``ForTesting`` is declared and used inside an
``#if DEBUG`` block (#1934). A seam outside such a block is stored and read in
every release build.

The check is textual. It reads each ``.swift`` file under
``langs/swift/Sources/VMx`` and follows the ``#if`` nesting. It reports each
line that contains ``ForTesting`` unless an enclosing block is exactly
``#if DEBUG`` and the line is in its first branch. A line in an ``#else`` or
``#elseif`` branch of that block is reported. Lines that start with ``//`` are
comments and are skipped.

Exit codes: 0 when there is no finding, 1 when there is one.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

SOURCE_DIR = "langs/swift/Sources/VMx"
MARKER = "ForTesting"
DEFAULT_ROOT = Path(__file__).resolve().parents[1]


def findings(root: Path) -> list[str]:
    """Return ``path:line: text`` for each seam reference outside ``#if DEBUG``."""
    result: list[str] = []
    for path in sorted((root / SOURCE_DIR).rglob("*.swift")):
        # One entry per open ``#if``: its condition, and whether the current
        # line is still in its first branch.
        stack: list[tuple[str, bool]] = []
        lines = path.read_text(encoding="utf-8").splitlines()
        for number, line in enumerate(lines, start=1):
            text = line.strip()
            if text.startswith("#if"):
                stack.append((text[3:].strip(), True))
            elif text.startswith(("#elseif", "#else")):
                if stack:
                    stack[-1] = (stack[-1][0], False)
            elif text.startswith("#endif"):
                if stack:
                    stack.pop()
            elif MARKER in line and not text.startswith("//"):
                if not any(condition == "DEBUG" and first for condition, first in stack):
                    result.append(f"{path.relative_to(root).as_posix()}:{number}: {text}")
    return result


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=DEFAULT_ROOT)
    args = parser.parse_args(argv)
    found = findings(args.root)
    if not found:
        print(f"OK: every Swift {MARKER} seam is inside #if DEBUG")
        return 0
    for finding in found:
        print(finding)
    print(
        f"FAIL: {len(found)} line(s) use a {MARKER} seam outside #if DEBUG. "
        "Declare and use test seams inside `#if DEBUG` (#1934).",
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    sys.exit(main())
