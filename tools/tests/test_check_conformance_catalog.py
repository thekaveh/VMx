"""Unit tests for tools/check-conformance-catalog.py (#1792).

Each test builds a small repository under tmp_path: a catalog, and chapters with
Conformance sections. The fixture is structurally clean; a test breaks one rule.
"""

from __future__ import annotations

import textwrap
from pathlib import Path

import check_conformance_catalog as ccat
import conformance_markers as cm
import pytest

CATALOG = textwrap.dedent(
    """\
    # 12 — Conformance test catalog

    ## 1. Identifier prefixes

    | Prefix      | Area                    | File              |
    | ----------- | ----------------------- | ----------------- |
    | `LIFE-NNN`  | Lifecycle state machine | `02-lifecycle.md` |
    | `GRP-NNN`   | GroupVM                 | `07-group-vm.md`  |
    | `DISP-NNN`  | Cross-cutting disposal  | `01-concepts.md`  |
    | `THEME-NNN` | Theme scenario          | `proposals/x.md`  |

    ## 2. Reading entries

    Each entry below follows Given/When/Then.

    ### 2.1 Notation conventions

    Notation text.

    ______________________________________________________________________

    ## 3. Lifecycle (`LIFE-NNN`)

    ### LIFE-001 — construct

    **Given** a freshly built VM
    **When** `construct()` is called
    **Then** the VM is `Constructed`

    ### LIFE-002 — destruct

    **Given** a constructed VM
    **When** `destruct()` is called
    **Then** the VM is `Destructed`

    ## 4. Groups (`GRP-NNN`)

    ### GRP-001 — members

    **Given** a group
    **When** a member is added
    **Then** the group lists the member

    ## 5. Disposal (`DISP-NNN`)

    ### DISP-001 — repeated disposal

    **Given** a disposed VM
    **When** `dispose()` is called again
    **Then** nothing changes

    ### DISP-002 — disposal of owned resources

    **Given** a VM with an owned resource
    **When** the VM is disposed
    **Then** the resource is disposed

    ## 6. Theme (`THEME-NNN`)

    ### THEME-001 — scenario

    **Given** an example application
    **When** the theme changes
    **Then** the view updates
    """
)

CHAPTERS = {
    "00-overview.md": textwrap.dedent(
        """\
        # 00 — Overview

        ## 1. Scope

        Text.
        """
    ),
    "01-concepts.md": textwrap.dedent(
        """\
        # 01 — Concepts

        ## 1. Overview

        Text.

        ## 5. Conformance

        Chapter 12 §5 states the cross-cutting `DISP-001` to `DISP-002` IDs.

        | IDs                    | Rules       |
        | ---------------------- | ----------- |
        | `DISP-001`..`DISP-002` | §1 overview |
        """
    ),
    "02-lifecycle.md": textwrap.dedent(
        """\
        # 02 — Lifecycle

        ## 1. States

        Text.

        ## 2. Operations

        ### 2.3 Owned resources

        Text.

        ## 3. Invariants

        Text.

        ## 9. Conformance

        Chapter 12 §3 holds the `LIFE` IDs, and §5 holds the `DISP` IDs.

        | IDs                    | Rules                               |
        | ---------------------- | ----------------------------------- |
        | `LIFE-001`..`LIFE-002` | §2 operations, §2.3 owned resources |
        | `DISP-001`             | §1 states, chapter 01 §5            |
        """
    ),
    "07-group-vm.md": textwrap.dedent(
        """\
        # 07 — Group VM

        ## 1. Members

        Text.

        ## 7. Conformance

        Chapter 12 §4 holds the `GRP` IDs.

        | IDs       | Rules      |
        | --------- | ---------- |
        | `GRP-001` | §1 members |
        """
    ),
}


def _repo(
    tmp_path: Path,
    *,
    catalog: str = CATALOG,
    chapters: dict[str, str] | None = None,
) -> Path:
    spec = tmp_path / "spec"
    spec.mkdir(parents=True, exist_ok=True)
    (spec / "12-conformance.md").write_text(catalog, encoding="utf-8")
    for name, text in {**CHAPTERS, **(chapters or {})}.items():
        (spec / name).write_text(text, encoding="utf-8")
    return tmp_path


def _replace(text: str, old: str, new: str) -> str:
    assert text.count(old) == 1, f"fixture text not found exactly once: {old!r}"
    return text.replace(old, new)


def _run(root: Path, capsys: pytest.CaptureFixture[str]) -> tuple[int, str]:
    code = ccat.main(["--repo-root", str(root)])
    return code, capsys.readouterr().out


def _catalog_line(prefix: str) -> int:
    for number, line in enumerate(CATALOG.splitlines(), start=1):
        if line.startswith(prefix):
            return number
    raise AssertionError(f"no catalog line starts with {prefix!r}")


def test_clean_fixture_passes(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    code, out = _run(_repo(tmp_path), capsys)

    assert code == 0, out


def test_removed_table_row_names_the_library_id(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    chapter = _replace(CHAPTERS["07-group-vm.md"], "| `GRP-001` | §1 members |\n", "")
    root = _repo(tmp_path, chapters={"07-group-vm.md": chapter})

    code, out = _run(root, capsys)

    heading_line = _catalog_line("### GRP-001")
    assert code == 1
    assert (
        f"spec/12-conformance.md:{heading_line}: GRP-001 is in no chapter Conformance table" in out
    )


def test_table_id_missing_from_catalog_is_named(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    chapter = _replace(
        CHAPTERS["02-lifecycle.md"],
        "| `DISP-001`             |",
        "| `DISP-001`, `DISP-099` |",
    )
    root = _repo(tmp_path, chapters={"02-lifecycle.md": chapter})

    code, out = _run(root, capsys)

    assert code == 1
    assert "spec/02-lifecycle.md:" in out
    assert "table ID DISP-099 is not in the catalog" in out


def test_range_row_with_an_id_past_the_catalog_is_named(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    chapter = _replace(
        CHAPTERS["02-lifecycle.md"],
        "| `LIFE-001`..`LIFE-002` |",
        "| `LIFE-001`..`LIFE-003` |",
    )
    root = _repo(tmp_path, chapters={"02-lifecycle.md": chapter})

    code, out = _run(root, capsys)

    assert code == 1
    assert "table ID LIFE-003 is not in the catalog" in out


def test_section_reference_naming_a_renamed_heading_fails(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    chapter = _replace(CHAPTERS["02-lifecycle.md"], "## 2. Operations", "## Operations")
    root = _repo(tmp_path, chapters={"02-lifecycle.md": chapter})

    code, out = _run(root, capsys)

    assert code == 1
    assert "spec/02-lifecycle.md:" in out
    assert "§2 names no heading of this chapter" in out


def test_catalog_sentence_naming_a_section_without_the_prefix_fails(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    chapter = _replace(
        CHAPTERS["02-lifecycle.md"],
        "Chapter 12 §3 holds the `LIFE` IDs",
        "Chapter 12 §4 holds the `LIFE` IDs",
    )
    root = _repo(tmp_path, chapters={"02-lifecycle.md": chapter})

    code, out = _run(root, capsys)

    assert code == 1
    assert "spec/02-lifecycle.md:" in out
    assert "§4 holds no LIFE ID" in out


def test_catalog_sentence_naming_a_prefix_no_section_holds_fails(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    chapter = _replace(
        CHAPTERS["02-lifecycle.md"],
        "and §5 holds the `DISP` IDs",
        "and §5 holds the `HUB` IDs",
    )
    root = _repo(tmp_path, chapters={"02-lifecycle.md": chapter})

    code, out = _run(root, capsys)

    assert code == 1
    assert "no HUB ID in catalog" in out


def test_catalog_sentence_range_naming_an_id_outside_the_section_fails(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    chapter = _replace(
        CHAPTERS["01-concepts.md"],
        "`DISP-001` to `DISP-002` IDs",
        "`DISP-001` to `DISP-003` IDs",
    )
    root = _repo(tmp_path, chapters={"01-concepts.md": chapter})

    code, out = _run(root, capsys)

    assert code == 1
    assert "spec/01-concepts.md:" in out
    assert "DISP-003 is not a heading of catalog §5" in out


def test_catalog_sentence_with_prefixes_held_across_sections_passes(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    # Each named section holds one of the clause's prefixes, and each prefix
    # has a heading in a named section, so the clause passes as written.
    chapter = _replace(
        CHAPTERS["02-lifecycle.md"],
        "Chapter 12 §3 holds the `LIFE` IDs, and §5 holds the `DISP` IDs.",
        "Chapter 12 §3 and §5 hold the `LIFE` and `DISP` IDs.",
    )
    root = _repo(tmp_path, chapters={"02-lifecycle.md": chapter})

    code, out = _run(root, capsys)

    assert code == 0, out


@pytest.mark.parametrize(
    "heading",
    [
        "### LIFE-23",
        "### life-004",
        "### RSTATES-001",
        "### COL-1000",
        "### DP-001",
        "###LIFE-005",
    ],
)
def test_malformed_id_heading_from_section_3_is_reported(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], heading: str
) -> None:
    catalog = _replace(
        CATALOG, "## 3. Lifecycle (`LIFE-NNN`)\n", f"## 3. Lifecycle (`LIFE-NNN`)\n\n{heading}\n"
    )
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 1
    assert f"malformed heading '{heading}'" in out


def test_section_2_numbered_heading_is_not_an_id_heading(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    # The clean fixture keeps `### 2.1 Notation conventions` in §2, so the
    # malformed-heading rule must not fire on it.
    code, out = _run(_repo(tmp_path), capsys)

    assert code == 0, out


def test_id_heading_with_an_unlisted_prefix_is_reported(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    catalog = _replace(
        CATALOG, "## 4. Groups (`GRP-NNN`)\n", "## 4. Groups (`GRP-NNN`)\n\n### NOTIF-001 — stray\n"
    )
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 1
    assert "NOTIF-001 prefix NOTIF is not in the §1 table" in out


def test_id_heading_with_an_unlisted_six_letter_prefix_is_reported(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    catalog = _replace(
        CATALOG,
        "## 4. Groups (`GRP-NNN`)\n",
        "## 4. Groups (`GRP-NNN`)\n\n### NOTIFY-001 — stray\n",
    )
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 1
    assert "NOTIFY-001 prefix NOTIFY is not in the §1 table" in out


def test_catalog_with_a_six_letter_prefix_passes(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    # A six-letter prefix (RSTATE) is a listed prefix, its heading is well
    # formed, and its chapter table row is checked like the others (#2116).
    theme_row = "| `THEME-NNN` | Theme scenario          | `proposals/x.md`  |\n"
    rstate_row = (
        "| `RSTATE-NNN` | Registered reactive state | `24-registered-reactive-state.md` |\n"
    )
    catalog = _replace(CATALOG, theme_row, theme_row + rstate_row)
    catalog += textwrap.dedent(
        """
        ## 7. Registered reactive state (`RSTATE-NNN`)

        ### RSTATE-001 — registration

        **Given** a registered state
        **When** the state is read
        **Then** the registration is returned
        """
    )
    chapter = textwrap.dedent(
        """\
        # 24 — Registered reactive state

        ## 1. Registration

        Text.

        ## 2. Conformance

        Chapter 12 §7 holds the `RSTATE` IDs.

        | IDs           | Rules           |
        | ------------- | --------------- |
        | `RSTATE-001`  | §1 registration |
        """
    )
    root = _repo(
        tmp_path,
        catalog=catalog,
        chapters={"24-registered-reactive-state.md": chapter},
    )

    code, out = _run(root, capsys)

    assert code == 0, out


def test_id_heading_under_a_section_of_another_prefix_is_reported(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    catalog = _replace(
        CATALOG,
        "## 4. Groups (`GRP-NNN`)\n",
        "## 4. Groups (`GRP-NNN`)\n\n### LIFE-003 — stray\n\n"
        "**Given** a VM\n**When** it is built\n**Then** it is `Constructed`\n",
    )
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 1
    assert "LIFE-003 is under §4, which holds GRP IDs" in out


def test_section_named_by_its_first_word_holds_its_prefix(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    catalog = _replace(CATALOG, "## 6. Theme (`THEME-NNN`)\n", "## 6. THEME — Theme scenario\n")
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 0, out


def test_ids_of_one_prefix_out_of_ascending_order_are_reported(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    catalog = _replace(
        CATALOG, "### DISP-001 — repeated disposal", "### DISP-003 — repeated disposal"
    )
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 1
    assert "DISP-002 comes after DISP-003 in §5" in out


def test_entry_without_given_is_reported(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    catalog = _replace(CATALOG, "**Given** a freshly built VM\n", "")
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 1
    assert "LIFE-001 has no **Given** clause" in out


def test_entry_without_then_is_reported(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    catalog = _replace(CATALOG, "**Then** the VM is `Constructed`\n", "")
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 1
    assert "LIFE-001 has no **Then** clause" in out


def test_entry_without_when_is_reported(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    catalog = _replace(CATALOG, "**When** `construct()` is called\n", "")
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 1
    assert "LIFE-001 has no **When** clause and no setup-only marker" in out


def test_setup_only_marker_stands_in_for_when(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    catalog = _replace(CATALOG, "**When** `construct()` is called\n", "**When** (setup only)\n")
    root = _repo(tmp_path, catalog=catalog)

    code, out = _run(root, capsys)

    assert code == 0, out


def test_chapter_without_conformance_section_is_reported(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    chapter = _replace(CHAPTERS["07-group-vm.md"], "## 7. Conformance", "## 7. Coverage")
    root = _repo(tmp_path, chapters={"07-group-vm.md": chapter})

    code, out = _run(root, capsys)

    assert code == 1
    assert "spec/07-group-vm.md:1: no `## N. Conformance` section" in out


GRP_001_THEN = "**Then** the group lists the member\n"


def _with_grp_001_line(line: str) -> str:
    """Return the fixture catalog with `line` as the last text of the GRP-001 entry."""
    return _replace(CATALOG, GRP_001_THEN, f"{GRP_001_THEN}\n{line}\n")


def _with_primitive_row(ids: str) -> str:
    """Return the fixture catalog with a one-row primitive table in section 1."""
    table = (
        "| Primitive    | Own prefix | IDs under other prefixes |\n"
        "| ------------ | ---------- | ------------------------ |\n"
        f"| `Resource`   | —          | {ids} |\n\n"
    )
    return _replace(CATALOG, "## 2. Reading entries\n", f"{table}## 2. Reading entries\n")


@pytest.mark.parametrize(
    "line",
    [
        "> Exemptions: Swift structural; Rust variant, debug-only.",
        "> Exemptions: C# structural; Python structural.",
        "> Exemptions: TypeScript single-thread.  ",
        "> Exemptions: Rust not-applicable.\n\n______________________________________\n",
        "```\n> Exemptions: Kotlin structural.\n```",
    ],
    ids=["two-flavors", "same-kind", "trailing-spaces", "before-a-break", "in-a-fence"],
)
def test_well_formed_exemption_line_passes(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], line: str
) -> None:
    code, out = _run(_repo(tmp_path, catalog=_with_grp_001_line(line)), capsys)

    assert code == 0, out


@pytest.mark.parametrize(
    ("line", "offset", "message"),
    [
        ("> Exemptions: Kotlin structural.", 0, "unknown flavor 'Kotlin'"),
        ("> Exemptions: Swift structral.", 0, "unknown exemption kind 'structral' for Swift"),
        ("> Exemptions: Swift.", 0, "unknown exemption kind '' for Swift"),
        ("> Exemptions: Rust variant; Swift variant.", 0, "Swift is repeated or out of order"),
        ("> Exemptions: Swift variant; Swift variant.", 0, "Swift is repeated or out of order"),
        ("> Exemptions: Swift variant, variant.", 0, "repeats a kind for Swift"),
        ("> Exemptions: Swift structural", 0, "does not have the form"),
        ("> exemptions: Swift structural.", 0, "does not have the form"),
        ("Exemptions: Swift structural.", 0, "does not have the form"),
        (
            "> Exemptions: Swift structural.\n\n> Exemptions: Rust variant.",
            2,
            "GRP-001 has a second exemption line",
        ),
        (
            "> Exemptions: Swift structural.\n\n> Spec: `07-group-vm.md` §1.",
            2,
            "GRP-001 has text after its exemption line",
        ),
    ],
)
def test_bad_exemption_line_is_reported(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
    line: str,
    offset: int,
    message: str,
) -> None:
    root = _repo(tmp_path, catalog=_with_grp_001_line(line))

    code, out = _run(root, capsys)

    # The exemption line follows the clause and one blank line.
    number = _catalog_line(GRP_001_THEN.strip()) + 2 + offset
    assert code == 1
    assert out.startswith(f"spec/12-conformance.md:{number}: ")
    assert message in out


def test_every_bad_exemption_line_is_reported(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    catalog = _replace(
        _with_grp_001_line("> Exemptions: Kotlin structural."),
        "Notation text.\n",
        "Notation text.\n\n> Exemptions: Swift structural.\n",
    )

    code, out = _run(_repo(tmp_path, catalog=catalog), capsys)

    assert code == 1
    assert "exemption line outside a catalog entry" in out
    assert "GRP-001: unknown flavor 'Kotlin'" in out


def test_exemption_line_is_read_from_a_crlf_catalog_with_no_final_newline(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    root = _repo(tmp_path)
    text = f"{CATALOG}\n> Exemptions: Swift structural."
    path = root / "spec/12-conformance.md"
    path.write_bytes(text.replace("\n", "\r\n").encode("utf-8"))

    code, out = _run(root, capsys)

    assert code == 0, out
    assert cm.parse_catalog_exemptions(path) == {"THEME-001": {"swift": ("structural",)}}


def test_primitive_table_naming_catalog_ids_passes(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    root = _repo(tmp_path, catalog=_with_primitive_row("`LIFE-001`..`LIFE-002`, `GRP-001`"))

    code, out = _run(root, capsys)

    assert code == 0, out


@pytest.mark.parametrize(
    ("ids", "message"),
    [
        ("`DISP-001`, `DISP-099`", "primitive table ID DISP-099 is not a catalog heading"),
        ("`DISP-002`..`DISP-003`", "primitive table ID DISP-003 is not a catalog heading"),
        ("`LIFE-001`..`GRP-001`", "malformed ID range `LIFE-001`..`GRP-001`"),
        ("`DISP-002`..`DISP-001`", "malformed ID range `DISP-002`..`DISP-001`"),
        ("`GRP-001`, `DISP-001a`", "is not a list of IDs"),
        ("GRP-001", "is not a list of IDs"),
        ("", "is not a list of IDs"),
    ],
)
def test_bad_primitive_table_cell_is_reported(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], ids: str, message: str
) -> None:
    root = _repo(tmp_path, catalog=_with_primitive_row(ids))

    code, out = _run(root, capsys)

    assert code == 1
    assert out.startswith(f"spec/12-conformance.md:{_catalog_line('## 2. Reading') + 2}: ")
    assert message in out


def test_missing_catalog_exits_2(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    (tmp_path / "spec").mkdir()

    code, _ = _run(tmp_path, capsys)

    assert code == 2


def test_repository_catalog_passes() -> None:
    # The checked-in catalog and chapters must satisfy the rules CI enforces.
    assert ccat.main([]) == 0


def test_repository_primitive_table_is_read(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    # A renamed header would switch the table check off without a message.
    spec = Path(ccat.__file__).resolve().parents[1] / "spec"
    chapters = {path.name: path.read_text(encoding="utf-8") for path in spec.glob("[0-9]*.md")}
    catalog = _replace(chapters.pop("12-conformance.md"), "`COL-032`..`COL-039`", "`COL-932`")

    code, out = _run(_repo(tmp_path, catalog=catalog, chapters=chapters), capsys)

    assert code == 1
    assert "primitive table ID COL-932 is not a catalog heading" in out
