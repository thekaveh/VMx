"""Unit tests for tools/check-showcase-parity.py."""

import json
from pathlib import Path

import check_showcase_parity as csp
import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]


def _build_valid_tree(root: Path) -> None:
    """Materialise a synthetic tree that satisfies parity for all four UI-backed examples."""
    cs = root / "examples/csharp/avalonia/NotesShowcase.Tests"
    py = root / "examples/python/textual/notes_showcase/tests"
    ts = root / "examples/typescript/react/notes-showcase/tests"
    sw = root / "examples/swift/notes-showcase/Tests"
    for d in (cs, py, ts, sw):
        d.mkdir(parents=True, exist_ok=True)
    for slug in csp.EXPECTED:
        (cs / f"{csp._pascal(slug)}Tests.cs").write_text("// stub\n")
        (py / f"test_{slug}.py").write_text("# stub\n")
        (ts / f"{csp._camel(slug)}.test.ts").write_text("// stub\n")
        (sw / f"{csp._pascal(slug)}Tests.swift").write_text("// stub\n")
    (cs / "ThemeVMTests.cs").write_text(
        "\n".join(f"[Fact]\npublic void THEME_{i:03d}_Scenario() {{ }}" for i in range(1, 6)),
        encoding="utf-8",
    )
    (py / "test_theme_vm.py").write_text(
        "\n".join(
            f'@pytest.mark.conformance("THEME-{i:03d}")\ndef test_THEME_{i:03d}_scenario(): pass'
            for i in range(1, 6)
        ),
        encoding="utf-8",
    )
    (ts / "themeVm.test.ts").write_text(
        "\n".join(f'describe("THEME-{i:03d} scenario", () => {{}});' for i in range(1, 6)),
        encoding="utf-8",
    )
    (sw / "ThemeVMTests.swift").write_text(
        "\n".join(f"func testTHEME{i:03d}_Scenario() {{ }}" for i in range(1, 6)),
        encoding="utf-8",
    )
    catalog = root / "spec/12-conformance.md"
    catalog.parent.mkdir(parents=True, exist_ok=True)
    catalog.write_text(
        "\n".join(
            ["### LIFE-001 — a library heading, not a scenario"]
            + [f"### THEME-{i:03d} — scenario {i}" for i in range(1, 6)]
        )
        + "\n",
        encoding="utf-8",
    )
    scope_doc = root / csp.RUST_SCOPE_DOC
    scope_doc.parent.mkdir(parents=True, exist_ok=True)
    scope_doc.write_text("\n".join(csp.RUST_SCOPE_TERMS), encoding="utf-8")
    for scenario in (csp.SCENARIO, csp.THEME_SCENARIO):
        (root / scenario).write_text(
            (REPO_ROOT / scenario).read_text(encoding="utf-8"), encoding="utf-8"
        )
    for flavor, directory in (("csharp", cs), ("python", py), ("typescript", ts), ("swift", sw)):
        (directory / csp.SCENARIO_ADAPTERS[flavor]).write_text(
            f'load("{csp.SCENARIO.name}")\nload("{csp.THEME_SCENARIO.name}")\n',
            encoding="utf-8",
        )


def test_expected_keys_pascal_case_for_csharp() -> None:
    keys = csp._expected_keys("csharp", "workspace_vm")
    # Keys are lowercase per the script's case-insensitive matching.
    assert "workspacevmtests" in keys


def test_expected_keys_pascal_case_for_swift() -> None:
    keys = csp._expected_keys("swift", "workspace_vm")
    # Swift uses the same `<Pascal>Tests` stem as C# (`…Tests.swift`).
    assert "workspacevmtests" in keys


def test_expected_keys_underscore_for_python() -> None:
    keys = csp._expected_keys("python", "workspace_vm")
    assert "test_workspace_vm" in keys


def test_expected_keys_camel_case_for_typescript() -> None:
    keys = csp._expected_keys("typescript", "workspace_vm")
    assert "workspacevm.test" in keys


def test_expected_slug_list_matches_documented_set() -> None:
    """Pin the EXPECTED list so accidental removals are caught."""
    assert "workspace_vm" in csp.EXPECTED
    assert "in_memory_repository" in csp.EXPECTED
    assert "theme_vm" in csp.EXPECTED
    assert len(csp.EXPECTED) == 11  # 10 VMs + 1 repository


def test_main_exits_zero_on_real_repo(monkeypatch, capsys) -> None:
    """main() against the actual repo should pass (sanity smoke)."""
    repo_root = Path(__file__).resolve().parents[2]
    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(repo_root)])
    assert csp.main() == 0
    assert "[OK]" in capsys.readouterr().out


def test_main_returns_one_when_a_slug_file_is_missing(tmp_path, monkeypatch, capsys) -> None:
    """A complete tree passes; deleting one slug's file makes parity fail (rc=1)."""
    _build_valid_tree(tmp_path)
    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 0  # sanity: synthetic tree is complete

    missing = tmp_path / "examples/python/textual/notes_showcase/tests/test_theme_vm.py"
    missing.unlink()
    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "missing test for 'theme_vm'" in capsys.readouterr().err


def test_main_returns_one_when_test_roots_absent(tmp_path, monkeypatch, capsys) -> None:
    """An empty repo root (no flavor test trees) reports each missing root and fails."""
    catalog = tmp_path / "spec/12-conformance.md"
    catalog.parent.mkdir(parents=True)
    catalog.write_text("### THEME-001 — scenario 1\n", encoding="utf-8")
    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "test root not found" in capsys.readouterr().err


def test_a_theme_heading_without_flagship_tests_fails(tmp_path, monkeypatch, capsys) -> None:
    """A THEME-006 heading in the catalog must fail every flagship, not pass silently."""
    _build_valid_tree(tmp_path)
    catalog = tmp_path / "spec/12-conformance.md"
    catalog.write_text(
        catalog.read_text(encoding="utf-8") + "### THEME-006 — synthetic scenario with no test\n",
        encoding="utf-8",
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    err = capsys.readouterr().err
    for flavor in ("csharp", "python", "typescript", "swift"):
        assert f"{flavor}: missing executable scenario marker 'THEME-006'" in err
    assert "no step covers ['THEME-006']" in err


def test_library_form_markers_satisfy_every_flagship(tmp_path, monkeypatch, capsys) -> None:
    """Each flavor's library marker counts for a THEME ID, with no name-based form present."""
    _build_valid_tree(tmp_path)
    cs = tmp_path / "examples/csharp/avalonia/NotesShowcase.Tests/ThemeVMTests.cs"
    py = tmp_path / "examples/python/textual/notes_showcase/tests/test_theme_vm.py"
    ts = tmp_path / "examples/typescript/react/notes-showcase/tests/themeVm.test.ts"
    sw = tmp_path / "examples/swift/notes-showcase/Tests/ThemeVMTests.swift"
    cs.write_text(
        "\n".join(
            f'[Fact]\n[Trait("Conformance", "THEME-{i:03d}")]\npublic void Scenario_{i}() {{ }}'
            for i in range(1, 6)
        ),
        encoding="utf-8",
    )
    py.write_text(
        "\n".join(
            f'@pytest.mark.conformance("THEME-{i:03d}")\ndef helper_{i}(): pass'
            for i in range(1, 6)
        ),
        encoding="utf-8",
    )
    ts.write_text(
        "\n".join(f'describe("THEME-{i:03d}", () => {{}});' for i in range(1, 6)),
        encoding="utf-8",
    )
    sw.write_text(
        "\n".join(
            f"/// THEME-{i:03d} — scenario {i}\nfunc testScenario{i}() {{ }}" for i in range(1, 6)
        ),
        encoding="utf-8",
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 0, capsys.readouterr().err


def test_a_commented_csharp_trait_is_not_a_theme_marker(tmp_path, monkeypatch, capsys) -> None:
    """A line-commented Conformance trait must not satisfy the C# THEME marker."""
    _build_valid_tree(tmp_path)
    cs = tmp_path / "examples/csharp/avalonia/NotesShowcase.Tests/ThemeVMTests.cs"
    cs.write_text(
        "\n".join(
            f'// [Trait("Conformance", "THEME-{i:03d}")]\n[Fact]\npublic void Scenario_{i}() {{ }}'
            for i in range(1, 6)
        ),
        encoding="utf-8",
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "csharp: missing executable scenario marker 'THEME-001'" in capsys.readouterr().err


def test_theme_ids_are_read_from_the_real_catalog() -> None:
    assert csp.theme_ids_from_catalog(REPO_ROOT) == [f"THEME-{i:03d}" for i in range(1, 6)]


def test_main_returns_one_when_the_catalog_declares_no_theme_id(
    tmp_path, monkeypatch, capsys
) -> None:
    _build_valid_tree(tmp_path)
    (tmp_path / "spec/12-conformance.md").write_text(
        "### LIFE-001 — only library IDs\n", encoding="utf-8"
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "declares no THEME-NNN scenario IDs" in capsys.readouterr().err


def test_main_returns_one_when_the_catalog_is_missing(tmp_path, monkeypatch, capsys) -> None:
    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "cannot read spec/12-conformance.md" in capsys.readouterr().err


def test_main_returns_one_when_theme_marker_is_missing(tmp_path, monkeypatch, capsys) -> None:
    """The THEME scenario IDs are checked, not just the ThemeVM test filename."""
    _build_valid_tree(tmp_path)
    theme_test = tmp_path / "examples" / "swift" / "notes-showcase" / "Tests" / "ThemeVMTests.swift"
    theme_test.write_text("THEME-001\nTHEME-002\nTHEME-003\nTHEME-004\n", encoding="utf-8")

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "THEME-005" in capsys.readouterr().err


def test_main_returns_one_when_theme_id_is_comment_only(tmp_path, monkeypatch, capsys) -> None:
    """THEME IDs in prose/comments must not satisfy executable test coverage."""
    _build_valid_tree(tmp_path)
    theme_test = (
        tmp_path
        / "examples"
        / "typescript"
        / "react"
        / "notes-showcase"
        / "tests"
        / "themeVm.test.ts"
    )
    theme_test.write_text(
        "// THEME-001 THEME-002 THEME-003 THEME-004 THEME-005\n",
        encoding="utf-8",
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "executable scenario marker" in capsys.readouterr().err


def test_main_returns_one_when_rust_reduced_scope_is_ambiguous(
    tmp_path, monkeypatch, capsys
) -> None:
    _build_valid_tree(tmp_path)
    (tmp_path / csp.RUST_SCOPE_DOC).write_text("Rust full parity showcase\n", encoding="utf-8")

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "reduced-companion scope" in capsys.readouterr().err


def test_output_labels_structural_and_behavioral_checks(tmp_path, monkeypatch, capsys) -> None:
    _build_valid_tree(tmp_path)
    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])

    assert csp.main() == 0
    out = capsys.readouterr().out
    assert "[OK] structural parity:" in out and "names and markers only" in out
    assert "[OK] behavioral parity: shared scenario 'notes-lifecycle-v1'" in out
    assert "[OK] behavioral parity: shared scenario 'theme-v1' (13 steps, THEME-001..005)" in out


def test_main_returns_one_when_a_flavor_lacks_the_scenario_adapter(
    tmp_path, monkeypatch, capsys
) -> None:
    _build_valid_tree(tmp_path)
    (tmp_path / "examples/swift/notes-showcase/Tests" / csp.SCENARIO_ADAPTERS["swift"]).unlink()

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "swift: no shared-scenario adapter" in capsys.readouterr().err


def test_main_returns_one_when_an_adapter_does_not_load_the_scenario(
    tmp_path, monkeypatch, capsys
) -> None:
    _build_valid_tree(tmp_path)
    adapter = (
        tmp_path / "examples/csharp/avalonia/NotesShowcase.Tests" / csp.SCENARIO_ADAPTERS["csharp"]
    )
    adapter.write_text("// a stub that asserts nothing\n", encoding="utf-8")

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "does not load notes-showcase-scenario.json" in capsys.readouterr().err


def test_main_returns_one_when_the_scenario_drops_a_required_path(
    tmp_path, monkeypatch, capsys
) -> None:
    _build_valid_tree(tmp_path)
    path = tmp_path / csp.SCENARIO
    scenario = json.loads(path.read_text(encoding="utf-8"))
    scenario["steps"] = [
        step
        for step in scenario["steps"]
        if step["action"] != "delete_selected_declined" and step["expect"].get("error") is None
    ]
    path.write_text(json.dumps(scenario), encoding="utf-8")

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    err = capsys.readouterr().err
    assert "['delete_selected_declined']" in err
    assert "no step expects a rejected operation" in err


def test_scenario_must_end_with_an_asserted_teardown() -> None:
    scenario = json.loads((REPO_ROOT / csp.SCENARIO).read_text(encoding="utf-8"))
    scenario["steps"] = scenario["steps"][:-1]

    assert "the scenario does not end with an asserted teardown" in csp._scenario_problems(scenario)


def test_main_returns_one_when_an_adapter_does_not_load_the_theme_scenario(
    tmp_path, monkeypatch, capsys
) -> None:
    _build_valid_tree(tmp_path)
    adapter = (
        tmp_path
        / "examples/typescript/react/notes-showcase/tests"
        / csp.SCENARIO_ADAPTERS["typescript"]
    )
    adapter.write_text(f"// loads {csp.SCENARIO.name} only\n", encoding="utf-8")

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    err = capsys.readouterr().err
    assert "typescript: 'sharedScenario.test.ts' does not load" in err
    assert "notes-showcase-theme-scenario.json" in err


def test_theme_scenario_must_cover_every_theme_id() -> None:
    scenario = json.loads((REPO_ROOT / csp.THEME_SCENARIO).read_text(encoding="utf-8"))
    scenario["steps"] = [step for step in scenario["steps"] if step.get("covers") != "THEME-004"]

    theme_ids = csp.theme_ids_from_catalog(REPO_ROOT)
    assert "no step covers ['THEME-004']" in csp._theme_scenario_problems(scenario, theme_ids)


def test_theme_scenario_must_keep_its_error_path_and_teardown() -> None:
    scenario = json.loads((REPO_ROOT / csp.THEME_SCENARIO).read_text(encoding="utf-8"))
    scenario["steps"] = [
        step for step in scenario["steps"][:-1] if step["expect"].get("error") is None
    ]

    problems = csp._theme_scenario_problems(scenario, csp.theme_ids_from_catalog(REPO_ROOT))
    assert "no step expects a rejected operation (error path)" in problems
    assert "the scenario does not end with an asserted teardown" in problems
    assert "no step exercises ['dispose']" in problems


def test_theme_scenario_steps_must_assert_the_theme_and_events() -> None:
    scenario = json.loads((REPO_ROOT / csp.THEME_SCENARIO).read_text(encoding="utf-8"))
    del scenario["steps"][1]["expect"]["theme"]
    del scenario["steps"][2]["expect"]["events"]

    problems = csp._theme_scenario_problems(scenario, csp.theme_ids_from_catalog(REPO_ROOT))
    assert "a step before dispose does not assert the theme" in problems
    assert "a step does not assert its ordered events" in problems


def test_the_repository_scenarios_have_no_problems() -> None:
    lifecycle = json.loads((REPO_ROOT / csp.SCENARIO).read_text(encoding="utf-8"))
    theme = json.loads((REPO_ROOT / csp.THEME_SCENARIO).read_text(encoding="utf-8"))

    assert csp._scenario_problems(lifecycle) == []
    assert csp._theme_scenario_problems(theme, csp.theme_ids_from_catalog(REPO_ROOT)) == []


# Each flavor's name-based THEME form, written only as a comment.
COMMENTED_THEME_FILES = {
    "python": (
        "examples/python/textual/notes_showcase/tests/test_theme_vm.py",
        "# def test_THEME_{i:03d}_scenario(): pass",
    ),
    "csharp": (
        "examples/csharp/avalonia/NotesShowcase.Tests/ThemeVMTests.cs",
        "// [Fact] public void THEME_{i:03d}_Scenario() {{ }}",
    ),
    "typescript": (
        "examples/typescript/react/notes-showcase/tests/themeVm.test.ts",
        '// describe("THEME-{i:03d} scenario", () => {{}});',
    ),
    "swift": (
        "examples/swift/notes-showcase/Tests/ThemeVMTests.swift",
        "// func testTHEME{i:03d}_Scenario() {{ }}",
    ),
}


@pytest.mark.parametrize("flavor", sorted(COMMENTED_THEME_FILES))
def test_a_commented_out_name_form_is_not_a_theme_marker(
    tmp_path, monkeypatch, capsys, flavor
) -> None:
    """A commented-out name-based THEME test declaration does not satisfy the check."""
    _build_valid_tree(tmp_path)
    relative, template = COMMENTED_THEME_FILES[flavor]
    (tmp_path / relative).write_text(
        "\n".join(template.format(i=i) for i in range(1, 6)) + "\n", encoding="utf-8"
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert f"{flavor}: missing executable scenario marker 'THEME-001'" in capsys.readouterr().err


def test_a_swift_doc_marker_inside_a_block_comment_is_not_a_theme_marker(
    tmp_path, monkeypatch, capsys
) -> None:
    """A whole Swift THEME test wrapped in a block comment does not satisfy the check."""
    _build_valid_tree(tmp_path)
    swift = tmp_path / "examples/swift/notes-showcase/Tests/ThemeVMTests.swift"
    swift.write_text(
        "\n".join(
            f"/*\n/// THEME-{i:03d} — scenario {i}\nfunc testScenario{i}() {{ }}\n*/"
            for i in range(1, 6)
        )
        + "\n",
        encoding="utf-8",
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "swift: missing executable scenario marker 'THEME-001'" in capsys.readouterr().err


def test_a_swift_name_form_inside_a_nested_block_comment_is_not_a_theme_marker(
    tmp_path, monkeypatch, capsys
) -> None:
    """Swift block comments nest, so the name form after an inner close is still commented out."""
    _build_valid_tree(tmp_path)
    swift = tmp_path / "examples/swift/notes-showcase/Tests/ThemeVMTests.swift"
    swift.write_text(
        "\n".join(
            f"/* outer /* inner */\nfunc testTHEME{i:03d}_Scenario() {{ }}\n*/" for i in range(1, 6)
        )
        + "\n",
        encoding="utf-8",
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "swift: missing executable scenario marker 'THEME-001'" in capsys.readouterr().err


def test_a_scenario_file_named_only_in_a_comment_does_not_load_it(
    tmp_path, monkeypatch, capsys
) -> None:
    """A shared-scenario adapter must load both scenario files in code, not in a comment."""
    _build_valid_tree(tmp_path)
    adapter = tmp_path / "examples/python/textual/notes_showcase/tests/test_shared_scenario.py"
    adapter.write_text(f"# {csp.SCENARIO.name} and {csp.THEME_SCENARIO.name}\n", encoding="utf-8")

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    err = capsys.readouterr().err
    assert f"python: 'test_shared_scenario.py' does not load {csp.SCENARIO.name}" in err
    assert f"python: 'test_shared_scenario.py' does not load {csp.THEME_SCENARIO.name}" in err


def test_a_scenario_file_named_only_in_a_docstring_does_not_load_it(
    tmp_path, monkeypatch, capsys
) -> None:
    """A Python adapter that names the scenario files only in a docstring does not load them."""
    _build_valid_tree(tmp_path)
    adapter = tmp_path / "examples/python/textual/notes_showcase/tests/test_shared_scenario.py"
    adapter.write_text(
        f'"""Loads {csp.SCENARIO.name} and {csp.THEME_SCENARIO.name}."""\n', encoding="utf-8"
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    err = capsys.readouterr().err
    assert f"python: 'test_shared_scenario.py' does not load {csp.SCENARIO.name}" in err
    assert f"python: 'test_shared_scenario.py' does not load {csp.THEME_SCENARIO.name}" in err


def test_a_commented_python_theme_marker_is_not_a_marker(tmp_path, monkeypatch, capsys) -> None:
    """A commented-out Python conformance marker does not satisfy the THEME check."""
    _build_valid_tree(tmp_path)
    theme_file = tmp_path / "examples/python/textual/notes_showcase/tests/test_theme_vm.py"
    theme_file.write_text(
        "\n".join(f'# @pytest.mark.conformance("THEME-{i:03d}")' for i in range(1, 6)) + "\n",
        encoding="utf-8",
    )

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "python: missing executable scenario marker 'THEME-001'" in capsys.readouterr().err


def test_a_python_theme_test_disabled_in_a_string_is_not_a_marker(
    tmp_path, monkeypatch, capsys
) -> None:
    """A THEME test turned into a string literal does not satisfy the THEME check."""
    _build_valid_tree(tmp_path)
    disabled = (
        '_DISABLED = """\n'
        '@pytest.mark.conformance("THEME-001")\n'
        "def test_THEME_001_scenario(): pass\n"
        '"""\n'
    )
    live = "\n".join(
        f'@pytest.mark.conformance("THEME-{i:03d}")\ndef test_THEME_{i:03d}_scenario(): pass'
        for i in range(2, 6)
    )
    theme_file = tmp_path / "examples/python/textual/notes_showcase/tests/test_theme_vm.py"
    theme_file.write_text(disabled + live + "\n", encoding="utf-8")

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "python: missing executable scenario marker 'THEME-001'" in capsys.readouterr().err


@pytest.mark.parametrize(
    "theme_001",
    [
        "#if false\n[Fact]\npublic void THEME_001_Scenario() { }\n#endif",
        '#if false\n[Fact, Trait("Conformance", "THEME-001")]\n'
        "public void Scenario_1() { }\n#endif",
        "#if DEBUG\n#if false\n[Fact]\npublic void THEME_001_Scenario() { }\n#endif\n#endif",
    ],
)
def test_a_csharp_theme_test_inside_if_false_is_not_a_marker(
    tmp_path, monkeypatch, capsys, theme_001
) -> None:
    """A C# THEME test that `#if false` excludes from compilation does not count."""
    _build_valid_tree(tmp_path)
    live = "\n".join(f"[Fact]\npublic void THEME_{i:03d}_Scenario() {{ }}" for i in range(2, 6))
    cs = tmp_path / "examples/csharp/avalonia/NotesShowcase.Tests/ThemeVMTests.cs"
    cs.write_text(theme_001 + "\n" + live + "\n", encoding="utf-8")

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 1
    assert "csharp: missing executable scenario marker 'THEME-001'" in capsys.readouterr().err


@pytest.mark.parametrize(
    "theme_001",
    [
        "#if false\n#else\n[Fact]\npublic void THEME_001_Scenario() { }\n#endif",
        "#if DEBUG\n[Fact]\npublic void THEME_001_Scenario() { }\n#endif",
    ],
)
def test_a_csharp_theme_test_in_a_compiled_branch_is_a_marker(
    tmp_path, monkeypatch, capsys, theme_001
) -> None:
    """The `#else` of `#if false`, and any other condition, still count."""
    _build_valid_tree(tmp_path)
    live = "\n".join(f"[Fact]\npublic void THEME_{i:03d}_Scenario() {{ }}" for i in range(2, 6))
    cs = tmp_path / "examples/csharp/avalonia/NotesShowcase.Tests/ThemeVMTests.cs"
    cs.write_text(theme_001 + "\n" + live + "\n", encoding="utf-8")

    monkeypatch.setattr("sys.argv", ["check-showcase-parity.py", "--root", str(tmp_path)])
    assert csp.main() == 0, capsys.readouterr().err
