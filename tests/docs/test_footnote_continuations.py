from __future__ import annotations

from scripts.docs.check_docs import unindented_footnote_paragraphs

# Lines 88 to 99 of compatibility-matrix.md at commit 89ce8175, before the
# paragraph after the Rust footnote was indented. Dashes are ASCII here; the
# check reads only the indentation.
LOST_INDENT = """\
[^rust-source]: Rust `0.1.0`, `0.2.0`, and `0.3.0` record historical
source-tree parity for spec 3.1.x through 3.3.x. Rust `0.13.0`, `0.14.0`,
`0.15.0`, `0.16.0`, `0.17.0`, `0.18.0`, and `0.19.0` record historical
source-tree parity for spec 3.13.x through 3.19.x.
They were not published to crates.io and do not imply
corresponding `rust-v*` tags or releases.

The same source-only history applies to Rust `0.20.0` through `0.22.0` for
spec 3.20.x and to Rust `0.23.0` for spec 3.21.x. The untagged C# `3.20.0-3.20.1`,
Python `3.20.0-3.20.1`, TypeScript `3.20.0-3.21.1`, and Swift `3.20.1` source lines,
and the untagged spec 3.21.x lines (C# `3.21.0`, Python `3.21.0`, TypeScript `3.22.0`,
and Swift `3.21.0`), are intentionally not listed as releases in the matrix.
"""


def test_paragraph_that_lost_the_footnote_indent_is_reported_once() -> None:
    assert unindented_footnote_paragraphs(LOST_INDENT) == [8]


def test_indented_continuation_after_a_blank_line_passes() -> None:
    text = "[^note]: First line.\n\n    Second paragraph of the same note.\n"

    assert unindented_footnote_paragraphs(text) == []


def test_heading_ends_the_footnote_region() -> None:
    text = "[^note]: Note text.\n\n## Next section\n\nRegular paragraph.\n"

    assert unindented_footnote_paragraphs(text) == []


def test_fenced_code_after_a_footnote_is_ignored() -> None:
    text = "[^note]: Note text.\n\n```text\nplain code\n```\n"

    assert unindented_footnote_paragraphs(text) == []
