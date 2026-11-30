"""The shared conformance-ID vocabulary lives in tools/conformance_markers.py.

The coverage checker and the checkers that reuse its catalog parser and marker
patterns import public names from that module. No tool defines its own loader
for the hyphenated coverage script, and none reads a private name of it.
"""

import importlib
import re
from pathlib import Path

TOOLS_DIR = Path(__file__).resolve().parents[1]
REUSING_CHECKERS = (
    "check-conformance-catalog.py",
    "check-conformance-execution.py",
    "check-showcase-parity.py",
)
SHARED_NAMES = (
    "ID_PATTERN",
    "SCENARIO_PREFIXES",
    "NON_CONFORMANCE_PREFIXES",
    "PY_MARK_PATTERN",
    "CS_TRAIT_PATTERN",
    "TS_DESCRIBE_PATTERN",
    "BLOCK_COMMENT_RE",
    "SWIFT_COMMENT_MARKER_PATTERN",
    "RUST_COMMENT_MARKER_PATTERN",
    "RUST_TEST_FN_PATTERN",
    "parse_catalog_ids",
    "parse_scenario_ids",
    "find_duplicate_catalog_ids",
    "python_marker_ids",
    "csharp_marker_ids",
    "typescript_marker_ids",
    "swift_marker_attaches_to_test",
    "rust_marker_attaches_to_test",
    "mask_rust_non_code",
)


def test_shared_names_are_public_in_conformance_markers():
    markers = importlib.import_module("conformance_markers")

    missing = [name for name in SHARED_NAMES if not hasattr(markers, name)]

    assert missing == []


def test_no_tool_defines_its_own_coverage_loader():
    offenders = [
        path.name
        for path in sorted(TOOLS_DIR.glob("*.py"))
        if "def _load_coverage_module" in path.read_text(encoding="utf-8")
    ]

    assert offenders == []


def test_reusing_checkers_do_not_read_private_coverage_names():
    private_access = re.compile(r"\bccc\._[A-Za-z]")
    offenders = [
        name
        for name in REUSING_CHECKERS
        if private_access.search((TOOLS_DIR / name).read_text(encoding="utf-8"))
    ]

    assert offenders == []
