"""Unit tests for tools/check-version-consistency.py.

The script is imported under the module name `check_version_consistency` (the
hyphen in the filename would prevent direct import; conftest.py pre-loads it
under the underscore alias via importlib so plain imports work in tests).
"""

import json
import subprocess
import textwrap
from pathlib import Path

import check_version_consistency as cvc
import pytest


def test_get_git_tags_propagates_timeout(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    monkeypatch.setattr(
        cvc.subprocess,
        "run",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(subprocess.TimeoutExpired("git", 1)),
    )

    with pytest.raises(subprocess.TimeoutExpired):
        cvc.get_git_tags(tmp_path)


# ── parse_spec_version ────────────────────────────────────────────────


def test_parse_spec_version(tmp_path: Path) -> None:
    spec_dir = tmp_path / "spec"
    spec_dir.mkdir()
    (spec_dir / "VERSION").write_text("2.6.0\n", encoding="utf-8")
    assert cvc.parse_spec_version(tmp_path) == "2.6.0"


def test_parse_spec_version_strips_whitespace(tmp_path: Path) -> None:
    spec_dir = tmp_path / "spec"
    spec_dir.mkdir()
    (spec_dir / "VERSION").write_text("  2.6.0  \n", encoding="utf-8")
    assert cvc.parse_spec_version(tmp_path) == "2.6.0"


# ── parse_csharp_versions ─────────────────────────────────────────────


def test_parse_csharp_versions(tmp_path: Path) -> None:
    csproj = tmp_path / "VMx.csproj"
    csproj.write_text(
        textwrap.dedent("""\
            <Project Sdk="Microsoft.NET.Sdk">
              <PropertyGroup>
                <Version>2.6.0</Version>
                <MinSpecVersion>2.6.0</MinSpecVersion>
              </PropertyGroup>
            </Project>
        """),
        encoding="utf-8",
    )
    info = cvc.parse_csharp_versions(csproj)
    assert info["package_id"] == "VMx"
    assert info["version"] == "2.6.0"
    assert info["min_spec_version"] == "2.6.0"
    assert info["tag_prefix"] == "csharp"
    assert info["require_current_spec"] == "true"


def test_parse_csharp_versions_different_patch(tmp_path: Path) -> None:
    csproj = tmp_path / "VMx.csproj"
    csproj.write_text(
        "<Version>2.7.1</Version><MinSpecVersion>2.7.0</MinSpecVersion>",
        encoding="utf-8",
    )
    info = cvc.parse_csharp_versions(csproj)
    assert info["version"] == "2.7.1"
    assert info["min_spec_version"] == "2.7.0"


def test_parse_csharp_versions_reads_explicit_unreleased_marker(tmp_path: Path) -> None:
    csproj = tmp_path / "VMx.Extensions.DependencyInjection.csproj"
    csproj.write_text("<Version>2.1.1</Version><IsUnreleased>true</IsUnreleased>", encoding="utf-8")

    assert cvc.parse_csharp_versions(csproj)["unreleased"] == "true"


def test_parse_csharp_versions_rejects_unmapped_package_namespace(
    tmp_path: Path,
) -> None:
    csproj = tmp_path / "VMx.Future.csproj"
    csproj.write_text(
        "<Project><PropertyGroup><PackageId>VMx.Future</PackageId>"
        "<Version>1.0.0</Version></PropertyGroup></Project>",
        encoding="utf-8",
    )

    with pytest.raises(ValueError, match="no collision-free release tag namespace"):
        cvc.parse_csharp_versions(csproj)


def test_collect_manifests_includes_csharp_companion_packages(tmp_path: Path) -> None:
    csharp_src = tmp_path / "langs" / "csharp" / "src"
    core = csharp_src / "VMx"
    notifications = csharp_src / "VMx.Notifications"
    di = csharp_src / "VMx.Extensions.DependencyInjection"
    core.mkdir(parents=True)
    notifications.mkdir()
    di.mkdir()

    (core / "VMx.csproj").write_text(
        "<Project><PropertyGroup><PackageId>VMx</PackageId><Version>3.1.0</Version>"
        "<MinSpecVersion>3.1.0</MinSpecVersion></PropertyGroup></Project>",
        encoding="utf-8",
    )
    (notifications / "VMx.Notifications.csproj").write_text(
        "<Project><PropertyGroup><PackageId>VMx.Notifications</PackageId>"
        "<Version>1.2.0</Version><MinSpecVersion>2.6.0</MinSpecVersion>"
        "</PropertyGroup></Project>",
        encoding="utf-8",
    )
    (di / "VMx.Extensions.DependencyInjection.csproj").write_text(
        "<Project><PropertyGroup><PackageId>VMx.Extensions.DependencyInjection</PackageId>"
        "<Version>2.1.0</Version><MinSpecVersion>2.1.0</MinSpecVersion>"
        "</PropertyGroup></Project>",
        encoding="utf-8",
    )

    manifests = cvc.collect_manifests(tmp_path)

    assert manifests["csharp"]["version"] == "3.1.0"
    assert manifests["csharp"]["require_current_spec"] == "true"
    assert manifests["csharp/VMx.Notifications"]["version"] == "1.2.0"
    assert manifests["csharp/VMx.Notifications"]["tag_prefix"] == "csharp-notifications"
    assert manifests["csharp/VMx.Notifications"]["require_current_spec"] == "false"
    assert manifests["csharp/VMx.Extensions.DependencyInjection"]["version"] == "2.1.0"
    assert (
        manifests["csharp/VMx.Extensions.DependencyInjection"]["tag_prefix"]
        == "csharp-dependency-injection"
    )


def test_csharp_companion_manifests_require_package_specific_tags_but_not_current_spec() -> None:
    manifests = {
        "csharp": {
            "version": "3.1.0",
            "min_spec_version": "3.1.0",
            "tag_prefix": "csharp",
            "require_current_spec": "true",
        },
        "csharp/VMx.Extensions.DependencyInjection": {
            "version": "2.1.0",
            "min_spec_version": "2.1.0",
            "tag_prefix": "csharp-dependency-injection",
            "require_current_spec": "false",
        },
    }

    assert cvc.check_min_spec_versions("3.1.0", manifests) == []

    missing = cvc.find_missing_tags("3.1.0", manifests, [], {"csharp-v3.1.0"})
    assert "csharp-dependency-injection-v2.1.0" in missing


# ── check_notifications_min_spec ──────────────────────────────────────

_REPO_ROOT = Path(__file__).resolve().parents[2]


def _write_notif_catalog(root: Path, headings: list[str]) -> None:
    (root / "spec").mkdir(parents=True, exist_ok=True)
    (root / "spec" / "12-conformance.md").write_text("\n\n".join(headings) + "\n", encoding="utf-8")


def _notif_manifests(min_spec: str) -> dict[str, dict[str, str]]:
    return {
        "csharp/VMx.Notifications": {
            "version": "1.2.0",
            "min_spec_version": min_spec,
            "require_current_spec": "false",
        }
    }


def test_notifications_min_spec_flags_value_below_newest_notif_rule(tmp_path: Path) -> None:
    _write_notif_catalog(
        tmp_path,
        [
            "### NOTIF-017 — Hub dispose resolves in-flight waiters with `Pending` — spec v2.5.0",
            "### NOTIF-018 — commands report `CanExecute == false` during VM disposal",
            "### NOTIF-019 — remaining time stops at resolution or disposal — spec v3.30.0",
        ],
    )

    issues = cvc.check_notifications_min_spec(tmp_path, _notif_manifests("2.6.0"))

    assert len(issues) == 1
    assert "'2.6.0' is below spec v3.30.0" in issues[0]


def test_notifications_min_spec_accepts_value_at_or_above_newest_notif_rule(
    tmp_path: Path,
) -> None:
    _write_notif_catalog(
        tmp_path,
        ["### NOTIF-011 — opacity decays — spec v2.1", "### NOTIF-019 — stops — spec v3.30.0"],
    )

    assert cvc.check_notifications_min_spec(tmp_path, _notif_manifests("3.30.0")) == []
    assert cvc.check_notifications_min_spec(tmp_path, _notif_manifests("3.31.0")) == []


def test_notifications_min_spec_compares_versions_numerically(tmp_path: Path) -> None:
    _write_notif_catalog(
        tmp_path,
        ["### NOTIF-001 — rule — spec v3.9.0", "### NOTIF-002 — rule — spec v3.10.0"],
    )

    # A string comparison ranks "3.9.0" above "3.10.0" and would miss this issue.
    assert len(cvc.check_notifications_min_spec(tmp_path, _notif_manifests("3.9.0"))) == 1
    assert cvc.check_notifications_min_spec(tmp_path, _notif_manifests("3.10.0")) == []


def test_notifications_min_spec_reads_two_part_suffix_as_x_y_0(tmp_path: Path) -> None:
    _write_notif_catalog(tmp_path, ["### NOTIF-011 — opacity decays — spec v2.1"])

    assert cvc.check_notifications_min_spec(tmp_path, _notif_manifests("2.1.0")) == []
    assert len(cvc.check_notifications_min_spec(tmp_path, _notif_manifests("2.0.9"))) == 1


def test_notifications_min_spec_skips_missing_catalog_or_companion(tmp_path: Path) -> None:
    assert cvc.check_notifications_min_spec(tmp_path, _notif_manifests("2.6.0")) == []

    _write_notif_catalog(tmp_path, ["### NOTIF-019 — stops — spec v3.30.0"])
    assert cvc.check_notifications_min_spec(tmp_path, {}) == []


def test_repository_notifications_min_spec_covers_newest_notif_rule() -> None:
    manifests = cvc.collect_manifests(_REPO_ROOT)

    assert cvc.check_notifications_min_spec(_REPO_ROOT, manifests) == []


def test_active_pre_v2_manifest_tag_is_enforced_while_historical_row_is_informational() -> None:
    missing = {
        "csharp-notifications-v1.2.0": ["csharp/VMx.Notifications manifest version='1.2.0'"],
        "csharp-v1.1.0": ["compatibility-matrix.md row '1.1.x' [csharp='1.1.0']"],
    }

    enforced, informational = cvc.partition_missing_tags(missing)

    assert set(enforced) == {"csharp-notifications-v1.2.0"}
    assert set(informational) == {"csharp-v1.1.0"}


def test_current_development_versions_includes_explicit_unreleased_companion() -> None:
    manifests = {
        "csharp/VMx.Extensions.DependencyInjection": {
            "version": "2.1.1",
            "unreleased": "true",
            "require_current_spec": "false",
        }
    }

    versions = cvc.current_development_versions("3.20.0", manifests, [])

    assert versions == {"3.20.0", "2.1.1"}


def test_current_development_tags_are_namespace_aware() -> None:
    rows = [
        {
            "spec_row": "3.22.x",
            "csharp": ["3.22.0"],
            "python": [],
            "typescript": ["3.23.0"],
            "swift": [],
            "rust": [],
        }
    ]

    tags = cvc.current_development_tags("3.22.0", {}, rows)

    assert "spec-v3.22.0" in tags
    assert "v3.22.0" not in tags
    assert "csharp-v3.22.0" in tags
    assert "typescript-v3.23.0" in tags
    assert "typescript-v3.22.0" not in tags


def test_current_development_tags_include_swiftpm_semantic_tag() -> None:
    rows = [
        {
            "spec_row": "3.22.x",
            "csharp": [],
            "python": [],
            "typescript": [],
            "swift": ["3.23.0"],
            "rust": [],
        }
    ]

    tags = cvc.current_development_tags("3.22.0", {}, rows)

    assert "spec-v3.22.0" in tags
    assert "swift-v3.23.0" in tags
    assert "v3.23.0" in tags
    assert "v3.22.0" not in tags


@pytest.mark.parametrize(
    ("spec_version", "manifests", "rows", "source"),
    [
        ("not-semver", {}, [], "spec/VERSION"),
        ("01.2.3", {}, [], "spec/VERSION"),
        ("1.02.3", {}, [], "spec/VERSION"),
        ("1.2.03", {}, [], "spec/VERSION"),
        ("\u0661.\u0662.\u0663", {}, [], "spec/VERSION"),
        ("3.22.0", {"typescript": {"version": "next"}}, [], "typescript version"),
        ("3.22.0", {"typescript": {"version": ""}}, [], "typescript version"),
        (
            "3.22.0",
            {"typescript": {"version": "3.22.0", "min_spec_version": ""}},
            [],
            "typescript min-spec version",
        ),
        (
            "3.22.0",
            {"python": {"version": "3.22.0", "min_spec_version": "current"}},
            [],
            "python min-spec version",
        ),
        (
            "3.22.0",
            {},
            [{"spec_row": "3.21.x", "typescript": ["bad"]}],
            "compatibility-matrix.md row '3.21.x' typescript version",
        ),
    ],
)
def test_validate_semver_values_rejects_malformed_sources(
    spec_version: str,
    manifests: dict[str, dict[str, str]],
    rows: list[dict[str, object]],
    source: str,
) -> None:
    assert any(
        source in issue for issue in cvc.validate_semver_values(spec_version, manifests, rows)
    )


def test_unparseable_tag_major_is_fail_closed() -> None:
    assert cvc._tag_major("typescript-vnot-semver") >= cvc.MIN_ENFORCED_MAJOR


def test_main_fails_closed_for_malformed_spec_version(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    _make_repo_v3(tmp_path)
    (tmp_path / "spec" / "VERSION").write_text("next\n", encoding="utf-8")
    monkeypatch.setattr(cvc, "get_git_tags", lambda _root: set(_TAGS_2_6_ONLY))

    assert cvc.main(["--repo-root", str(tmp_path)]) == 1


def test_main_fails_closed_for_malformed_matrix_cell(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    _make_repo_v3(tmp_path)
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(
        matrix.read_text(encoding="utf-8").replace("2.6.0  |", "2.6.0-beta |", 1),
        encoding="utf-8",
    )
    monkeypatch.setattr(cvc, "get_git_tags", lambda _root: set(_TAGS_2_6_ONLY))

    assert cvc.main(["--repo-root", str(tmp_path)]) == 1


def test_changelog_sections_require_current_version_and_substantive_body(
    tmp_path: Path,
) -> None:
    (tmp_path / "langs/python").mkdir(parents=True)
    changelog = tmp_path / "langs/python/CHANGELOG.md"
    manifests = {
        "python": {"version": "3.22.0"},
    }

    changelog.write_text(
        "## [Unreleased]\n\n## [3.22.0]\n\n### Fixed\n\n- Repaired packaging.\n",
        encoding="utf-8",
    )
    assert cvc.check_changelog_sections(tmp_path, manifests) == []

    changelog.write_text("## [Unreleased]\n\n## [3.22.0]\n\n### Fixed\n", encoding="utf-8")
    assert cvc.check_changelog_sections(tmp_path, manifests) == [
        "  python: CHANGELOG section '3.22.0' has no substantive release notes"
    ]


@pytest.mark.parametrize("heading", ["unreleased", " Unreleased ", "Draft"])
def test_changelog_sections_reject_malformed_bracketed_keys(tmp_path: Path, heading: str) -> None:
    (tmp_path / "langs/python").mkdir(parents=True)
    changelog = tmp_path / "langs/python/CHANGELOG.md"
    changelog.write_text(
        f"## [Unreleased]\n\n## [{heading}]\n\n- Hidden pending note.\n\n"
        "## [3.22.0]\n\n- Current release.\n",
        encoding="utf-8",
    )
    manifests = {"python": {"version": "3.22.0"}}

    assert cvc.check_changelog_sections(tmp_path, manifests) == [
        f"  {changelog}: invalid bracketed CHANGELOG section key {heading!r}"
    ]


def test_changelog_sections_reject_duplicate_version_keys(tmp_path: Path) -> None:
    (tmp_path / "langs/python").mkdir(parents=True)
    changelog = tmp_path / "langs/python/CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "## [3.22.0]\n\n- First release body.\n\n"
        "## [3.22.0]\n\n- Duplicate release body.\n",
        encoding="utf-8",
    )
    manifests = {"python": {"version": "3.22.0"}}

    assert cvc.check_changelog_sections(tmp_path, manifests) == [
        f"  {changelog}: duplicate bracketed CHANGELOG section key '3.22.0'"
    ]


def test_changelog_sections_accept_linked_version_key(tmp_path: Path) -> None:
    (tmp_path / "langs/python").mkdir(parents=True)
    changelog = tmp_path / "langs/python/CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "## [3.22.0](https://example.test/compare) (2026-07-23)\n\n"
        "- Current release.\n",
        encoding="utf-8",
    )
    manifests = {"python": {"version": "3.22.0"}}

    assert cvc.check_changelog_sections(tmp_path, manifests) == []


def test_changelog_sections_require_unreleased_then_current_descending_history(
    tmp_path: Path,
) -> None:
    (tmp_path / "langs/python").mkdir(parents=True)
    changelog = tmp_path / "langs/python/CHANGELOG.md"
    manifests = {"python": {"version": "3.22.0"}}

    changelog.write_text(
        "## [99.0.0]\n\n- Hidden pending work.\n\n"
        "## [Unreleased]\n\n"
        "## [3.22.0]\n\n- Current release.\n",
        encoding="utf-8",
    )
    assert cvc.check_changelog_sections(tmp_path, manifests) == [
        f"  {changelog}: [Unreleased] must be the first bracketed CHANGELOG section"
    ]

    changelog.write_text(
        "## [Unreleased]\n\n"
        "## [99.0.0]\n\n- Hidden pending work.\n\n"
        "## [3.22.0]\n\n- Current release.\n",
        encoding="utf-8",
    )
    assert cvc.check_changelog_sections(tmp_path, manifests) == [
        f"  {changelog}: first core version '99.0.0' != manifest version '3.22.0'"
    ]

    changelog.write_text(
        "## [Unreleased]\n\n"
        "## [3.22.0]\n\n- Current release.\n\n"
        "## [3.20.0]\n\n- Older release.\n\n"
        "## [3.21.0]\n\n- Out-of-order release.\n",
        encoding="utf-8",
    )
    assert cvc.check_changelog_sections(tmp_path, manifests) == [
        f"  {changelog}: core CHANGELOG versions are not strictly descending at '3.20.0', '3.21.0'"
    ]


def test_csharp_companion_changelog_section_uses_package_identity(
    tmp_path: Path,
) -> None:
    (tmp_path / "langs/csharp").mkdir(parents=True)
    (tmp_path / "langs/csharp/CHANGELOG.md").write_text(
        "## [Unreleased]\n\n## [VMx.Notifications 1.2.0]\n\n- Initial package.\n",
        encoding="utf-8",
    )
    manifests = {
        "csharp/VMx.Notifications": {
            "package_id": "VMx.Notifications",
            "version": "1.2.0",
        }
    }

    assert cvc.check_changelog_sections(tmp_path, manifests) == []


@pytest.mark.parametrize(
    ("flavor", "package_id", "current", "newer"),
    [
        ("csharp", "", "3.22.1", "99.0.0"),
        (
            "csharp/VMx.Notifications",
            "VMx.Notifications",
            "1.2.0",
            "VMx.Notifications 99.0.0",
        ),
        (
            "csharp/VMx.Extensions.DependencyInjection",
            "VMx.Extensions.DependencyInjection",
            "2.1.1",
            "VMx.Extensions.DependencyInjection 99.0.0",
        ),
    ],
)
def test_csharp_changelog_requires_manifest_version_first_in_each_namespace(
    tmp_path: Path,
    flavor: str,
    package_id: str,
    current: str,
    newer: str,
) -> None:
    (tmp_path / "langs/csharp").mkdir(parents=True)
    heading = f"{package_id} {current}" if package_id else current
    changelog = tmp_path / "langs/csharp/CHANGELOG.md"
    changelog.write_text(
        f"## [Unreleased]\n\n## [{newer}]\n\n- Hidden pending work.\n\n"
        f"## [{heading}]\n\n- Current release.\n",
        encoding="utf-8",
    )
    manifests = {
        flavor: {
            "version": current,
            **({"package_id": package_id} if package_id else {}),
        }
    }
    namespace = package_id or "core"

    assert cvc.check_changelog_sections(tmp_path, manifests) == [
        f"  {changelog}: first {namespace} version '99.0.0' != manifest version {current!r}"
    ]


def test_csharp_changelog_rejects_package_qualified_core_alias(tmp_path: Path) -> None:
    (tmp_path / "langs/csharp").mkdir(parents=True)
    changelog = tmp_path / "langs/csharp/CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n## [VMx 3.22.1]\n\n- Ambiguous core release.\n",
        encoding="utf-8",
    )

    assert cvc.check_changelog_sections(tmp_path, {"csharp": {"version": "3.22.1"}}) == [
        f"  {changelog}: invalid bracketed CHANGELOG section key 'VMx 3.22.1'"
    ]


# ── parse_python_versions ─────────────────────────────────────────────


def test_parse_python_versions(tmp_path: Path) -> None:
    about = tmp_path / "__about__.py"
    about.write_text(
        textwrap.dedent("""\
            __version__ = "2.6.1"  # x-release-please-version
            __min_spec_version__ = "2.6.0"
        """),
        encoding="utf-8",
    )
    info = cvc.parse_python_versions(about)
    assert info["version"] == "2.6.1"
    assert info["min_spec_version"] == "2.6.0"


def test_parse_python_versions_single_quotes(tmp_path: Path) -> None:
    about = tmp_path / "__about__.py"
    about.write_text(
        "__version__ = '2.5.0'\n__min_spec_version__ = '2.5.0'\n",
        encoding="utf-8",
    )
    info = cvc.parse_python_versions(about)
    assert info["version"] == "2.5.0"
    assert info["min_spec_version"] == "2.5.0"


# ── parse_typescript_versions ─────────────────────────────────────────


def test_parse_typescript_versions(tmp_path: Path) -> None:
    pkg = tmp_path / "package.json"
    pkg.write_text(json.dumps({"name": "@thekaveh/vmx", "version": "2.6.0"}), encoding="utf-8")
    src = tmp_path / "src"
    src.mkdir()
    (src / "version.ts").write_text(
        'export const __minSpecVersion__ = "2.6.0";\n',
        encoding="utf-8",
    )
    info = cvc.parse_typescript_versions(pkg, src)
    assert info["version"] == "2.6.0"
    assert info["min_spec_version"] == "2.6.0"


def test_parse_typescript_versions_no_min_spec(tmp_path: Path) -> None:
    """If no __minSpecVersion__ is found in src/, min_spec_version is empty."""
    pkg = tmp_path / "package.json"
    pkg.write_text(json.dumps({"version": "2.6.0"}), encoding="utf-8")
    src = tmp_path / "src"
    src.mkdir()
    (src / "index.ts").write_text("export const x = 1;\n", encoding="utf-8")
    info = cvc.parse_typescript_versions(pkg, src)
    assert info["version"] == "2.6.0"
    assert info["min_spec_version"] == ""


def test_check_typescript_example_locks_match_package_version(tmp_path: Path) -> None:
    for relative in cvc.TYPESCRIPT_EXAMPLE_LOCKS:
        lock_path = tmp_path / relative
        lock_path.parent.mkdir(parents=True, exist_ok=True)
        lock_path.write_text(
            json.dumps(
                {
                    "packages": {
                        "../../../../langs/typescript": {
                            "name": "@thekaveh/vmx",
                            "version": "3.21.0",
                        }
                    }
                }
            ),
            encoding="utf-8",
        )

    assert cvc.check_typescript_example_locks(tmp_path, "3.21.0") == []


def test_check_typescript_packed_example_locks_match_package_version(tmp_path: Path) -> None:
    for relative in cvc.TYPESCRIPT_EXAMPLE_LOCKS:
        lock_path = tmp_path / relative
        lock_path.parent.mkdir(parents=True, exist_ok=True)
        lock_path.write_text(
            json.dumps(
                {
                    "packages": {
                        "node_modules/@thekaveh/vmx": {
                            "version": "3.21.0",
                            "resolved": "file:../../../../langs/typescript",
                        }
                    }
                }
            ),
            encoding="utf-8",
        )

    assert cvc.check_typescript_example_locks(tmp_path, "3.21.0") == []


def test_check_typescript_example_locks_reports_stale_metadata(tmp_path: Path) -> None:
    lock_path = tmp_path / cvc.TYPESCRIPT_EXAMPLE_LOCKS[0]
    lock_path.parent.mkdir(parents=True)
    lock_path.write_text(
        json.dumps(
            {
                "packages": {
                    "../../../../langs/typescript": {
                        "name": "@thekaveh/vmx",
                        "version": "3.8.0",
                    }
                }
            }
        ),
        encoding="utf-8",
    )

    issues = cvc.check_typescript_example_locks(tmp_path, "3.21.0")

    assert len(issues) == 1
    assert "3.8.0" in issues[0]
    assert "3.21.0" in issues[0]


def test_check_rust_example_locks_report_stale_local_package_version(tmp_path: Path) -> None:
    lock_path = tmp_path / cvc.RUST_EXAMPLE_LOCKS[0]
    lock_path.parent.mkdir(parents=True)
    lock_path.write_text(
        'version = 4\n\n[[package]]\nname = "vmx-rs"\nversion = "0.25.0"\n',
        encoding="utf-8",
    )

    issues = cvc.check_rust_example_locks(tmp_path, "0.26.0")

    assert len(issues) == 1
    assert "0.25.0" in issues[0]
    assert "0.26.0" in issues[0]


# ── parse_swift_versions ──────────────────────────────────────────────


def test_parse_swift_versions(tmp_path: Path) -> None:
    ver = tmp_path / "Version.swift"
    ver.write_text(
        textwrap.dedent("""\
            public enum VMxVersion {
                public static let current = "2.6.0"
                public static let minSpecVersion = "2.6.0"
            }
        """),
        encoding="utf-8",
    )
    info = cvc.parse_swift_versions(ver)
    assert info["version"] == "2.6.0"
    assert info["min_spec_version"] == "2.6.0"


# ── parse_matrix ──────────────────────────────────────────────────────


def test_strip_html_comments_handles_multiline_comments() -> None:
    assert cvc._strip_html_comments("3.22.1 <!-- first\nsecond --> stable") == "3.22.1  stable"


def test_parse_matrix_basic(tmp_path: Path) -> None:
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(
        textwrap.dedent("""\
            # Spec ↔ language compatibility matrix

            ## 1. Matrix

            | spec  | csharp | python | typescript | swift          | rust |
            | ----- | ------ | ------ | ---------- | -------------- | ---- |
            | 2.6.x | 2.6.0  | 2.6.1  | 2.6.0      | 2.6.0 (subset) | —    |
            | 2.5.x | 2.5.0  | 2.5.0  | 2.5.0      | 2.5.0 (subset) | —    |
            | 2.0.x | 2.0.0  | 2.0.0  | 2.0.0      | —              | —    |
        """),
        encoding="utf-8",
    )
    rows = cvc.parse_matrix(matrix)
    assert len(rows) == 3

    row_26 = next(r for r in rows if r["spec_row"] == "2.6.x")
    assert row_26["csharp"] == ["2.6.0"]
    assert row_26["python"] == ["2.6.1"]
    assert row_26["typescript"] == ["2.6.0"]
    assert row_26["swift"] == ["2.6.0"]  # "(subset)" stripped

    row_25 = next(r for r in rows if r["spec_row"] == "2.5.x")
    assert row_25["csharp"] == ["2.5.0"]
    assert row_25["swift"] == ["2.5.0"]

    row_20 = next(r for r in rows if r["spec_row"] == "2.0.x")
    assert row_20["swift"] == []  # "—" → empty


def test_parse_matrix_maps_flavors_by_header_name(tmp_path: Path) -> None:
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(
        textwrap.dedent("""\
            | spec | python | csharp | typescript | swift | rust |
            | --- | --- | --- | --- | --- | --- |
            | 3.22.x | 3.22.1 | 3.22.0 | 3.23.0 | 3.22.0 | 0.25.0 |
        """),
        encoding="utf-8",
    )

    assert cvc.parse_matrix(matrix) == [
        {
            "spec_row": "3.22.x",
            "csharp": ["3.22.0"],
            "python": ["3.22.1"],
            "typescript": ["3.23.0"],
            "swift": ["3.22.0"],
            "rust": ["0.25.0"],
        }
    ]


def test_parse_matrix_handles_version_range(tmp_path: Path) -> None:
    """A version-range cell (en-dash separator) should yield two version entries."""
    # The real compatibility-matrix.md uses U+2013 (EN DASH) for ranges.
    en = "\u2013"  # EN DASH (U+2013), same char used in compatibility-matrix.md
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(
        textwrap.dedent(f"""\
            | spec  | csharp             | python             | typescript         | swift | rust |
            | ----- | ------------------ | ------------------ | ------------------ | ----- | ---- |
            | 1.1.x | 1.1.0 {en} 1.2.0  | 1.1.0 {en} 1.2.0  | 1.1.0 {en} 1.2.0  | —     | —    |
        """),
        encoding="utf-8",
    )
    rows = cvc.parse_matrix(matrix)
    assert len(rows) == 1
    row = rows[0]
    assert sorted(row["csharp"]) == ["1.1.0", "1.2.0"]
    assert sorted(row["python"]) == ["1.1.0", "1.2.0"]
    assert row["swift"] == []


@pytest.mark.parametrize(
    "content",
    [
        "# no table\n",
        "| spec | csharp | python | typescript | swift | rust |\n"
        "| --- | --- | --- | --- | --- | --- |\n",
        "| spec | csharp | python | typescript | swift | rust |\n"
        "| --- | --- | --- | --- | --- | --- |\n"
        "| 3.22.z | 3.22.0 | — | — | — | — |\n",
        "| spec | csharp | python | typescript | swift | rust |\n"
        "| --- | --- | --- | --- | --- | --- |\n"
        "| 3.22.x | 3.22.0oops | — | — | — | — |\n",
        "| spec | csharp | python | typescript | swift | rust |\n"
        "| --- | --- | --- | --- | --- | --- |\n"
        "| 3.22.x | 3.22.0-beta | — | — | — | — |\n",
        "| spec | csharp | python | typescript | swift |\n"
        "| --- | --- | --- | --- | --- |\n"
        "| 3.22.x | 3.22.0 | — | — | — |\n",
        "| spec | csharp | python | typescript | swift | rust |\n"
        "| --- | --- | --- | --- | --- | --- |\n"
        "| 3.22.x | 3.22.0 | — | — | — | — |\n"
        "| 3.22.x | 3.22.1 | — | — | — | — |\n",
    ],
)
def test_parse_matrix_rejects_missing_or_malformed_claims(tmp_path: Path, content: str) -> None:
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(content, encoding="utf-8")

    with pytest.raises(ValueError, match="compatibility matrix"):
        cvc.parse_matrix(matrix)


def test_parse_matrix_marks_legacy_semantic_tag_row(tmp_path: Path) -> None:
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(
        textwrap.dedent("""\
            | spec                               | csharp | python | typescript | swift  | rust |
            | ---------------------------------- | ------ | ------ | ---------- | ------ | ---- |
            | 3.20.x[^legacy-semantic-tag-only] | —      | —      | —          | 3.20.0 | —    |
        """),
        encoding="utf-8",
    )

    assert cvc.parse_matrix(matrix) == [
        {
            "spec_row": "3.20.x",
            "legacy_semantic_tag_only": True,
            "csharp": [],
            "python": [],
            "typescript": [],
            "swift": ["3.20.0"],
            "rust": [],
        }
    ]


def test_parse_matrix_marks_source_only_row(tmp_path: Path) -> None:
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(
        "| spec | csharp | python | typescript | swift | rust |\n"
        "| --- | --- | --- | --- | --- | --- |\n"
        "| 3.22.x[^source-only] | 3.22.1 | 3.22.1 | 3.23.1 | 3.23.0 | 0.26.0 |\n",
        encoding="utf-8",
    )

    rows = cvc.parse_matrix(matrix)

    assert rows[0]["source_only"] is True
    assert rows[0]["spec_row"] == "3.22.x"


def test_parse_matrix_dash_cell(tmp_path: Path) -> None:
    """A '—' or '-' cell means no release for that flavor/spec pair."""
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(
        textwrap.dedent("""\
            | spec  | csharp | python | typescript | swift | rust |
            | ----- | ------ | ------ | ---------- | ----- | ---- |
            | 1.0.x | 1.0.0  | 1.0.0  | —          | —     | —    |
        """),
        encoding="utf-8",
    )
    rows = cvc.parse_matrix(matrix)
    row = rows[0]
    assert row["typescript"] == []
    assert row["swift"] == []
    assert row["csharp"] == ["1.0.0"]


# ── check_min_spec_versions ───────────────────────────────────────────


def test_check_min_spec_versions_all_match() -> None:
    manifests = {
        "csharp": {"version": "2.6.0", "min_spec_version": "2.6.0"},
        "python": {"version": "2.6.1", "min_spec_version": "2.6.0"},
    }
    issues = cvc.check_min_spec_versions("2.6.0", manifests)
    assert issues == []


def test_check_min_spec_versions_mismatch() -> None:
    manifests = {
        "csharp": {"version": "2.6.0", "min_spec_version": "2.5.0"},  # stale
    }
    issues = cvc.check_min_spec_versions("2.6.0", manifests)
    assert len(issues) == 1
    assert "csharp" in issues[0]
    assert "2.5.0" in issues[0]
    assert "2.6.0" in issues[0]


# ── find_missing_tags ─────────────────────────────────────────────────


def test_find_missing_tags_flags_fabricated_matrix_row() -> None:
    """(a) A matrix row that claims versions but has zero matching tags is flagged."""
    rows = [
        {
            "spec_row": "2.5.x",
            "csharp": ["2.5.0"],
            "python": ["2.5.0"],
            "typescript": ["2.5.0"],
            "swift": ["2.5.0"],
        }
    ]
    tags: set[str] = set()  # no tags at all
    missing = cvc.find_missing_tags("2.6.0", {}, rows, tags)

    assert "csharp-v2.5.0" in missing
    assert "python-v2.5.0" in missing
    assert "typescript-v2.5.0" in missing
    assert "swift-v2.5.0" in missing
    assert "spec-v2.5.0" in missing
    assert "v2.5.0" in missing


def test_find_missing_tags_assigns_generic_semver_tag_to_swift_not_spec() -> None:
    """The generic tag is SwiftPM's semantic tag, not a duplicate spec tag."""
    manifests = {
        "csharp": {"version": "2.6.0", "min_spec_version": "2.6.0"},
        "python": {"version": "2.6.1", "min_spec_version": "2.6.0"},
        "swift": {"version": "2.7.0", "min_spec_version": "2.6.0"},
    }
    # Flavor tags exist but the spec and Swift semantic tags are absent.
    tags = {"csharp-v2.6.0", "python-v2.6.1", "swift-v2.7.0"}
    missing = cvc.find_missing_tags("2.6.0", manifests, [], tags)

    assert "spec-v2.6.0" in missing
    assert "v2.6.0" not in missing
    assert "v2.7.0" in missing
    # Flavor tags are present, so not reported
    assert "csharp-v2.6.0" not in missing
    assert "python-v2.6.1" not in missing
    assert "swift-v2.7.0" not in missing


def test_find_missing_tags_passes_fully_consistent_fixture() -> None:
    """(c) A fully-consistent fixture produces an empty missing-tag dict."""
    rows = [
        {
            "spec_row": "2.6.x",
            "csharp": ["2.6.0"],
            "python": ["2.6.0"],
            "typescript": ["2.6.0"],
            "swift": ["2.6.0"],
        }
    ]
    manifests = {
        "csharp": {"version": "2.6.0", "min_spec_version": "2.6.0"},
        "python": {"version": "2.6.0", "min_spec_version": "2.6.0"},
        "typescript": {"version": "2.6.0", "min_spec_version": "2.6.0"},
        "swift": {"version": "2.6.0", "min_spec_version": "2.6.0"},
    }
    tags = {
        "csharp-v2.6.0",
        "python-v2.6.0",
        "typescript-v2.6.0",
        "swift-v2.6.0",
        "spec-v2.6.0",
        "v2.6.0",
    }
    missing = cvc.find_missing_tags("2.6.0", manifests, rows, tags)
    assert not missing

    issues = cvc.check_min_spec_versions("2.6.0", manifests)
    assert not issues


def test_find_missing_tags_deduplicates_same_tag_from_matrix_and_manifest() -> None:
    """spec-v2.6.0 is implied by both the manifest and matrix; it must appear once."""
    rows = [
        {
            "spec_row": "2.6.x",
            "csharp": ["2.6.0"],
            "python": ["2.6.0"],
            "typescript": ["2.6.0"],
            "swift": ["2.6.0"],
        }
    ]
    manifests = {
        "csharp": {"version": "2.6.0", "min_spec_version": "2.6.0"},
    }
    tags: set[str] = set()  # nothing tagged
    missing = cvc.find_missing_tags("2.6.0", manifests, rows, tags)

    # spec-v2.6.0 is missing — appears exactly once as a dict key
    assert "spec-v2.6.0" in missing
    # The reasons list may mention both sources, but the key is deduplicated
    assert isinstance(missing["spec-v2.6.0"], list)


def test_find_missing_tags_skips_empty_flavor_cells() -> None:
    """A '—' cell in the matrix should not generate any missing-tag report."""
    rows = [
        {
            "spec_row": "2.3.x",
            "csharp": ["2.3.0"],
            "python": ["2.3.0"],
            "typescript": ["2.3.0"],
            "swift": [],  # no swift release for 2.3.x
        }
    ]
    tags = {
        "csharp-v2.3.0",
        "python-v2.3.0",
        "typescript-v2.3.0",
        "spec-v2.3.0",
        "v2.3.0",
    }
    missing = cvc.find_missing_tags("2.6.0", {}, rows, tags)
    assert "swift-v2.3.0" not in missing


def test_find_missing_tags_does_not_invent_release_tags_for_source_only_rust_row() -> None:
    rows = [
        {
            "spec_row": "3.2.x",
            "csharp": [],
            "python": [],
            "typescript": [],
            "swift": [],
            "rust": ["0.2.0"],
        }
    ]

    missing = cvc.find_missing_tags("3.3.0", {}, rows, set())

    assert "rust-v0.2.0" in missing
    assert "spec-v3.2.0" not in missing
    assert "v3.2.0" not in missing


def test_find_missing_tags_skips_explicit_source_only_matrix_row() -> None:
    rows = [
        {
            "spec_row": "3.22.x",
            "source_only": True,
            "csharp": ["3.22.1"],
            "python": ["3.22.1"],
            "typescript": ["3.23.1"],
            "swift": ["3.23.0"],
            "rust": ["0.26.0"],
        }
    ]

    missing = cvc.find_missing_tags("3.23.0", {}, rows, set())

    assert "spec-v3.22.0" not in missing
    assert "csharp-v3.22.1" not in missing
    assert "python-v3.22.1" not in missing
    assert "typescript-v3.23.1" not in missing
    assert "swift-v3.23.0" not in missing
    assert "v3.23.0" not in missing
    assert "rust-v0.26.0" not in missing


def test_find_missing_tags_does_not_require_generic_tag_without_swift_release() -> None:
    rows = [
        {
            "spec_row": "4.0.x",
            "csharp": ["4.0.0"],
            "python": [],
            "typescript": [],
            "swift": [],
            "rust": [],
        }
    ]

    missing = cvc.find_missing_tags("4.1.0", {}, rows, set())

    assert "spec-v4.0.0" in missing
    assert "v4.0.0" not in missing


def test_find_missing_tags_requires_generic_tag_for_each_swift_release() -> None:
    rows = [
        {
            "spec_row": "4.0.x",
            "csharp": [],
            "python": [],
            "typescript": [],
            "swift": ["4.1.0"],
            "rust": [],
        }
    ]

    missing = cvc.find_missing_tags("4.2.0", {}, rows, {"swift-v4.1.0", "spec-v4.0.0"})

    assert "v4.1.0" in missing
    assert "v4.0.0" not in missing


def test_find_missing_tags_requires_release_tags_for_stable_rust_only_row() -> None:
    rows = [
        {
            "spec_row": "4.0.x",
            "csharp": [],
            "python": [],
            "typescript": [],
            "swift": [],
            "rust": ["2.0.0"],
        }
    ]

    missing = cvc.find_missing_tags("4.1.0", {}, rows, set())

    assert "rust-v2.0.0" in missing
    assert "spec-v4.0.0" in missing
    assert "v4.0.0" not in missing


def test_find_missing_tags_accepts_explicit_legacy_semantic_tag_only_row() -> None:
    rows = [
        {
            "spec_row": "3.20.x",
            "legacy_semantic_tag_only": True,
            "csharp": [],
            "python": [],
            "typescript": [],
            "swift": ["3.20.0"],
            "rust": [],
        }
    ]
    tags = {"v3.20.0", "swift-v3.20.0"}

    missing = cvc.find_missing_tags("3.21.0", {}, rows, tags)

    assert "spec-v3.20.0" not in missing
    assert "v3.20.0" not in missing
    assert "swift-v3.20.0" not in missing


# ── main integration ───────────────────────────────────────────────────


def _make_repo(tmp_path: Path) -> None:
    """Set up a minimal repo layout for main() integration tests."""
    # spec/VERSION
    spec_dir = tmp_path / "spec"
    spec_dir.mkdir()
    (spec_dir / "VERSION").write_text("2.6.0\n", encoding="utf-8")

    # compatibility-matrix.md (one clean 2.6.x row, one problem 2.5.x row)
    (tmp_path / "compatibility-matrix.md").write_text(
        textwrap.dedent("""\
            # matrix

            ## 1. Matrix

            | spec  | csharp | python | typescript | swift | rust |
            | ----- | ------ | ------ | ---------- | ----- | ---- |
            | 2.6.x | 2.6.0  | 2.6.0  | 2.6.0      | 2.6.0 | —    |
            | 2.5.x | 2.5.0  | 2.5.0  | 2.5.0      | 2.5.0 | —    |
        """),
        encoding="utf-8",
    )

    # C# manifest
    cs_dir = tmp_path / "langs" / "csharp" / "src" / "VMx"
    cs_dir.mkdir(parents=True)
    (cs_dir / "VMx.csproj").write_text(
        "<Version>2.6.0</Version><MinSpecVersion>2.6.0</MinSpecVersion>",
        encoding="utf-8",
    )

    # Python manifest
    py_dir = tmp_path / "langs" / "python" / "src" / "vmx"
    py_dir.mkdir(parents=True)
    (py_dir / "__about__.py").write_text(
        '__version__ = "2.6.0"\n__min_spec_version__ = "2.6.0"\n',
        encoding="utf-8",
    )

    # TypeScript manifest
    ts_dir = tmp_path / "langs" / "typescript"
    ts_dir.mkdir(parents=True)
    (ts_dir / "package.json").write_text(json.dumps({"version": "2.6.0"}), encoding="utf-8")
    ts_src = ts_dir / "src"
    ts_src.mkdir()
    (ts_src / "version.ts").write_text(
        'export const __minSpecVersion__ = "2.6.0";\n', encoding="utf-8"
    )

    # Swift manifest
    swift_dir = tmp_path / "langs" / "swift" / "Sources" / "VMx"
    swift_dir.mkdir(parents=True)
    (swift_dir / "Version.swift").write_text(
        'public static let current = "2.6.0"\npublic static let minSpecVersion = "2.6.0"\n',
        encoding="utf-8",
    )
    for flavor in ("csharp", "python", "typescript", "swift"):
        (tmp_path / "langs" / flavor / "CHANGELOG.md").write_text(
            "## [Unreleased]\n\n## [2.6.0]\n\n- Current release.\n",
            encoding="utf-8",
        )


def test_main_exits_nonzero_when_tags_missing(tmp_path: Path, monkeypatch: object) -> None:
    """main() returns 1 when a 2.x matrix row has versions but no enforced tags exist."""
    _make_repo(tmp_path)
    # Have 2.6.x flavor tags but missing spec-v2.6.0, v2.6.0, and all 2.5.x tags.
    # The 2.5.x and spec/repo-wide gaps are major-2 → enforced → exit 1.
    import check_version_consistency as _cvc

    monkeypatch.setattr(
        _cvc,
        "get_git_tags",
        lambda _root: {
            "csharp-v2.6.0",
            "python-v2.6.0",
            "typescript-v2.6.0",
            "swift-v2.6.0",
        },
    )
    rc = _cvc.main(["--repo-root", str(tmp_path)])
    assert rc == 1


def test_main_exits_zero_when_fully_consistent(tmp_path: Path, monkeypatch: object) -> None:
    """main() returns 0 when every claimed version has a matching tag."""
    _make_repo(tmp_path)
    import check_version_consistency as _cvc

    full_tags = {
        "csharp-v2.6.0",
        "python-v2.6.0",
        "typescript-v2.6.0",
        "swift-v2.6.0",
        "spec-v2.6.0",
        "v2.6.0",
        "csharp-v2.5.0",
        "python-v2.5.0",
        "typescript-v2.5.0",
        "swift-v2.5.0",
        "spec-v2.5.0",
        "v2.5.0",
    }
    monkeypatch.setattr(_cvc, "get_git_tags", lambda _root: full_tags)
    rc = _cvc.main(["--repo-root", str(tmp_path)])
    assert rc == 0


def test_main_exits_2_when_spec_version_missing(tmp_path: Path) -> None:
    """main() returns 2 if spec/VERSION is absent."""
    (tmp_path / "compatibility-matrix.md").write_text("# empty\n", encoding="utf-8")
    import check_version_consistency as _cvc

    rc = _cvc.main(["--repo-root", str(tmp_path)])
    assert rc == 2


def test_main_exits_2_when_matrix_missing(tmp_path: Path) -> None:
    """main() returns 2 if compatibility-matrix.md is absent."""
    spec_dir = tmp_path / "spec"
    spec_dir.mkdir()
    (spec_dir / "VERSION").write_text("2.6.0\n", encoding="utf-8")
    import check_version_consistency as _cvc

    rc = _cvc.main(["--repo-root", str(tmp_path)])
    assert rc == 2


def test_main_reports_min_spec_version_mismatch(tmp_path: Path, monkeypatch: object) -> None:
    """main() returns 1 and reports mismatching minSpecVersion fields."""
    _make_repo(tmp_path)
    # Overwrite C# manifest with a stale minSpecVersion
    cs_dir = tmp_path / "langs" / "csharp" / "src" / "VMx"
    (cs_dir / "VMx.csproj").write_text(
        "<Version>2.6.0</Version><MinSpecVersion>2.5.0</MinSpecVersion>",
        encoding="utf-8",
    )
    import check_version_consistency as _cvc

    # Provide all needed tags so the only error is the minSpecVersion mismatch
    full_tags = {
        "csharp-v2.6.0",
        "python-v2.6.0",
        "typescript-v2.6.0",
        "swift-v2.6.0",
        "spec-v2.6.0",
        "v2.6.0",
        "csharp-v2.5.0",
        "python-v2.5.0",
        "typescript-v2.5.0",
        "swift-v2.5.0",
        "spec-v2.5.0",
        "v2.5.0",
    }
    monkeypatch.setattr(_cvc, "get_git_tags", lambda _root: full_tags)
    rc = _cvc.main(["--repo-root", str(tmp_path)])
    assert rc == 1


# ── MIN_ENFORCED_MAJOR: pre-2.0 tolerance (VMX-060) ───────────────────


def test_main_tolerates_missing_1x_tags(tmp_path: Path, monkeypatch: object) -> None:
    """(VMX-060a) A 1.x matrix row with no matching tags exits 0 (informational only)."""
    spec_dir = tmp_path / "spec"
    spec_dir.mkdir()
    (spec_dir / "VERSION").write_text("2.6.0\n", encoding="utf-8")
    (tmp_path / "compatibility-matrix.md").write_text(
        textwrap.dedent("""\
            # matrix

            ## 1. Matrix

            | spec  | csharp | python | typescript | swift | rust |
            | ----- | ------ | ------ | ---------- | ----- | ---- |
            | 2.6.x | 2.6.0  | 2.6.0  | 2.6.0      | 2.6.0 | —    |
            | 1.1.x | 1.1.0  | 1.1.0  | 1.1.0      | —     | —    |
            | 1.0.x | 1.0.0  | 1.0.0  | —          | —     | —    |
        """),
        encoding="utf-8",
    )
    # Minimal manifests at 2.6.0
    cs_dir = tmp_path / "langs" / "csharp" / "src" / "VMx"
    cs_dir.mkdir(parents=True)
    (cs_dir / "VMx.csproj").write_text(
        "<Version>2.6.0</Version><MinSpecVersion>2.6.0</MinSpecVersion>",
        encoding="utf-8",
    )
    py_dir = tmp_path / "langs" / "python" / "src" / "vmx"
    py_dir.mkdir(parents=True)
    (py_dir / "__about__.py").write_text(
        '__version__ = "2.6.0"\n__min_spec_version__ = "2.6.0"\n',
        encoding="utf-8",
    )
    ts_dir = tmp_path / "langs" / "typescript"
    ts_dir.mkdir(parents=True)
    (ts_dir / "package.json").write_text(json.dumps({"version": "2.6.0"}), encoding="utf-8")
    ts_src = ts_dir / "src"
    ts_src.mkdir()
    (ts_src / "version.ts").write_text(
        'export const __minSpecVersion__ = "2.6.0";\n', encoding="utf-8"
    )
    for flavor in ("csharp", "python", "typescript"):
        (tmp_path / "langs" / flavor / "CHANGELOG.md").write_text(
            "## [Unreleased]\n\n## [2.6.0]\n\n- Current release.\n",
            encoding="utf-8",
        )
    import check_version_consistency as _cvc

    # Provide all 2.6.x tags but NO 1.x tags.
    all_2_6_tags = {
        "csharp-v2.6.0",
        "python-v2.6.0",
        "typescript-v2.6.0",
        "swift-v2.6.0",
        "spec-v2.6.0",
        "v2.6.0",
    }
    monkeypatch.setattr(_cvc, "get_git_tags", lambda _root: all_2_6_tags)
    rc = _cvc.main(["--repo-root", str(tmp_path)])
    # 1.x gaps are informational only; must not cause exit 1.
    assert rc == 0


def test_main_still_fails_2x_missing_tags(tmp_path: Path, monkeypatch: object) -> None:
    """(VMX-060b) A 2.x matrix row with missing tags still exits 1 after the policy change."""
    _make_repo(tmp_path)  # matrix has 2.6.x and 2.5.x rows (both major=2)
    import check_version_consistency as _cvc

    # Only 2.6.x flavor tags — spec-v2.6.0, v2.6.0, and all 2.5.x tags absent.
    # Major-2 gaps → enforced → exit 1.
    monkeypatch.setattr(
        _cvc,
        "get_git_tags",
        lambda _root: {
            "csharp-v2.6.0",
            "python-v2.6.0",
            "typescript-v2.6.0",
            "swift-v2.6.0",
        },
    )
    rc = _cvc.main(["--repo-root", str(tmp_path)])
    assert rc == 1


# ── _tag_version helper ───────────────────────────────────────────────


def test_tag_version_extracts_semver() -> None:
    assert cvc._tag_version("csharp-v3.0.0") == "3.0.0"
    assert cvc._tag_version("spec-v3.0.0") == "3.0.0"
    assert cvc._tag_version("v3.0.0") == "3.0.0"
    assert cvc._tag_version("python-v2.6.1") == "2.6.1"


def test_tag_version_empty_when_unparseable() -> None:
    assert cvc._tag_version("not-a-tag") == ""


def test_release_tag_rejects_substantive_unreleased_notes(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n### Fixed\n\n- Not in the tagged section.\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog) == [
        f"  {changelog}: [Unreleased] contains substantive notes at tag publication"
    ]


@pytest.mark.parametrize("note", ["#Pending breaking change.", "    # Pending code example."])
def test_release_tag_treats_hash_prefixed_nonheadings_as_substantive(
    tmp_path: Path, note: str
) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        f"## [Unreleased]\n\n{note}\n\n## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog) == [
        f"  {changelog}: [Unreleased] contains substantive notes at tag publication"
    ]


def test_release_tag_accepts_empty_unreleased_section(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog) == []


def test_release_tag_rejects_duplicate_unreleased_sections(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n## [Unreleased]\n\n- Hidden pending note.\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog) == [
        f"  {changelog}: expected exactly one [Unreleased] section"
    ]


@pytest.mark.parametrize("indent", [" ", "  ", "   "])
def test_release_tag_rejects_indented_duplicate_unreleased_section(
    tmp_path: Path, indent: str
) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n## [3.22.1]\n\nTagged notes.\n\n"
        f"{indent}## [Unreleased]\n\n- Hidden pending note.\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog) == [
        f"  {changelog}: expected exactly one [Unreleased] section"
    ]


@pytest.mark.parametrize(
    "heading",
    [
        "##  [Unreleased]",
        "##\t[Unreleased]",
        "  ##  [Unreleased]",
        "[Unreleased]\n---",
        "**[Unreleased]**\n---",
        "Draft\n---",
        r"## \[Unreleased]",
        "## &#91;Unreleased]",
        "## &#x5B;Unreleased]",
        "## **[Unreleased]**",
        "## <span>[Unreleased]</span>",
        "## Draft",
        "##",
    ],
)
def test_release_tag_rejects_noncanonical_markdown_h2(tmp_path: Path, heading: str) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        f"## [Unreleased]\n\n## [3.22.1]\n\nTagged notes.\n\n{heading}\n\n- Hidden pending note.\n",
        encoding="utf-8",
    )

    first_line = heading.splitlines()[0]
    assert cvc.check_release_unreleased(changelog) == [
        f"  {changelog}: noncanonical bracketed CHANGELOG H2 {first_line!r}"
    ]


@pytest.mark.parametrize("fence", ["```", "~~~"])
def test_release_tag_ignores_heading_examples_inside_fences(tmp_path: Path, fence: str) -> None:
    # The C# notes renderer reads CommonMark, so fenced examples are not headings.
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n\n"
        f"{fence}markdown\n## [Unreleased]\n## Draft\nDraft\n---\n{fence}\n",
        encoding="utf-8",
    )

    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == []
    # #1381: the release-notes extractor would end a section at each raw "##" line.
    assert cvc.check_release_unreleased(changelog) == [
        f"  {changelog}: line {line} {text!r} starts with '##' but is not a CHANGELOG "
        "heading (it is inside a code block or HTML block); the release-notes "
        "extractor would end the section there"
        for line, text in ((14, "## [Unreleased]"), (15, "## Draft"))
    ]


@pytest.mark.parametrize(
    "html_block",
    [
        "<!--\n```\n-->",
        "<script>\n```\n</SCRIPT>",
    ],
)
def test_release_gates_do_not_open_a_fence_inside_an_html_block(
    tmp_path: Path, html_block: str
) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n\n"
        f"{html_block}\n"
        "## [Unreleased]\n\n- Hidden pending note.\n\n"
        "```\n",
        encoding="utf-8",
    )

    expected = [f"  {changelog}: expected exactly one [Unreleased] section"]
    assert cvc.check_release_unreleased(changelog) == expected
    assert cvc.check_csharp_unreleased_structure(changelog) == expected
    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == expected


def test_release_gates_ignore_list_contained_fenced_heading_examples(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n\n"
        "- Changelog example:\n"
        "  ## [Unreleased]\n"
        "- ```markdown\n"
        "  ## [Unreleased]\n"
        "  ```\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog) == []
    assert cvc.check_csharp_unreleased_structure(changelog) == []
    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == []


def test_empty_list_does_not_capture_a_later_indented_heading(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n## [3.22.1]\n\n-\n\n  ## [Unreleased]\n\n- Hidden pending note.\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog) == [
        f"  {changelog}: expected exactly one [Unreleased] section"
    ]


def test_release_gates_do_not_let_type7_html_interrupt_a_paragraph(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n"
        "Tagged notes.\n"
        "<span>\n"
        "## [Unreleased]\n\n- Hidden pending note.\n",
        encoding="utf-8",
    )

    expected = [f"  {changelog}: expected exactly one [Unreleased] section"]
    assert cvc.check_release_unreleased(changelog) == expected
    assert cvc.check_csharp_unreleased_structure(changelog) == expected
    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == expected


@pytest.mark.parametrize(
    "prefix",
    [
        "Tagged notes.\n2. paragraph continuation",
        "Tagged notes.\n*",
        "<span =>",
        "</span bogus>",
        '<x "bad">',
        "<source attr",
    ],
)
def test_release_gates_follow_commonmark_block_parsing_for_duplicate_sections(
    tmp_path: Path, prefix: str
) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n"
        f"{prefix}\n"
        "   ## [Unreleased]\n\n- Hidden pending note.\n",
        encoding="utf-8",
    )

    expected = [f"  {changelog}: expected exactly one [Unreleased] section"]
    assert cvc.check_release_unreleased(changelog) == expected
    assert cvc.check_csharp_unreleased_structure(changelog) == expected
    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == expected


def test_release_gates_use_current_commonmark_html_block_tags(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n\n"
        "<search attr\n"
        "## [Unreleased]\n\n"
        "- This heading is inside the HTML block.\n",
        encoding="utf-8",
    )

    # #1381: an extractor-read CHANGELOG rejects the raw "##" line instead.
    assert cvc.check_release_unreleased(changelog) == [
        f"  {changelog}: line 14 '## [Unreleased]' starts with '##' but is not a CHANGELOG "
        "heading (it is inside a code block or HTML block); the release-notes "
        "extractor would end the section there"
    ]
    assert cvc.check_csharp_unreleased_structure(changelog) == []
    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == []


@pytest.mark.parametrize(
    "preceding_block",
    ["### Fixed", "- Tagged note.", "> Quoted note.", "[release]: https://example.test"],
)
def test_release_gates_treat_dash_lines_after_blocks_as_thematic_breaks(
    tmp_path: Path, preceding_block: str
) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n"
        f"{preceding_block}\n---\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog) == []
    assert cvc.check_csharp_unreleased_structure(changelog) == []
    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == []


@pytest.mark.parametrize("heading", ["unreleased", " Unreleased ", "Draft"])
def test_release_tag_rejects_malformed_bracketed_keys(tmp_path: Path, heading: str) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        f"## [Unreleased]\n\n## [{heading}]\n\n- Hidden pending note.\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog) == [
        f"  {changelog}: invalid bracketed CHANGELOG section key {heading!r}"
    ]


def test_csharp_release_tag_checks_only_selected_package_notes(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n- Pending companion fix.\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog, "VMx") == []
    assert cvc.check_release_unreleased(changelog, "VMx.Notifications") == [
        f"  {changelog}: [Unreleased] VMx.Notifications contains substantive notes "
        "at tag publication"
    ]


@pytest.mark.parametrize("package", cvc.CSHARP_UNRELEASED_PACKAGES)
@pytest.mark.parametrize("note", ["#Pending breaking change.", "    # Pending code example."])
def test_csharp_release_gates_treat_hash_prefixed_nonheadings_as_substantive(
    tmp_path: Path, package: str, note: str
) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    package_sections = "".join(
        f"### {candidate}\n\n{note if candidate == package else ''}\n"
        for candidate in cvc.CSHARP_UNRELEASED_PACKAGES
    )
    changelog.write_text(
        f"## [Unreleased]\n\n{package_sections}\n## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_csharp_unreleased_structure(changelog) == []
    for candidate in cvc.CSHARP_UNRELEASED_PACKAGES:
        expected = (
            [
                f"  {changelog}: [Unreleased] {candidate} contains substantive notes "
                "at tag publication"
            ]
            if candidate == package
            else []
        )
        assert cvc.check_release_unreleased(changelog, candidate) == expected


def test_csharp_release_tag_requires_selected_package_heading(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n### VMx\n\n## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_release_unreleased(changelog, "VMx.Extensions.DependencyInjection") == [
        f"  {changelog}: [Unreleased] missing VMx.Extensions.DependencyInjection package section"
    ]


def test_csharp_unreleased_structure_rejects_uncategorized_notes(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n- Escapes every package gate.\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_csharp_unreleased_structure(changelog) == [
        f"  {changelog}: [Unreleased] contains notes outside a C# package section"
    ]


def test_csharp_unreleased_structure_requires_unique_ordered_sections(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx.Notifications\n\n"
        "### VMx\n\n"
        "### VMx\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    assert cvc.check_csharp_unreleased_structure(changelog) == [
        f"  {changelog}: [Unreleased] C# package sections must appear exactly once "
        "in VMx, VMx.Notifications, VMx.Extensions.DependencyInjection order"
    ]


def test_csharp_release_gates_reject_duplicate_unreleased_sections(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [Unreleased]\n\n"
        "### VMx\n\n- Hidden core fix.\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    expected = [f"  {changelog}: expected exactly one [Unreleased] section"]
    assert cvc.check_csharp_unreleased_structure(changelog) == expected
    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == expected


@pytest.mark.parametrize("heading", ["unreleased", " Unreleased ", "Draft"])
def test_csharp_release_gates_reject_malformed_bracketed_keys(tmp_path: Path, heading: str) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        f"## [{heading}]\n\n- Hidden pending note.\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    expected = [f"  {changelog}: invalid bracketed CHANGELOG section key {heading!r}"]
    assert cvc.check_csharp_unreleased_structure(changelog) == expected
    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == expected


@pytest.mark.parametrize(
    "heading",
    [
        "##  [Unreleased]",
        "##\t[Unreleased]",
        "[Unreleased]\n---",
        "**[Unreleased]**\n---",
        "Draft\n---",
        r"## \[Unreleased]",
        "## &#91;Unreleased]",
        "## &#x5B;Unreleased]",
        "## **[Unreleased]**",
        "## <span>[Unreleased]</span>",
        "## Draft",
        "##",
    ],
)
def test_csharp_release_gates_reject_noncanonical_markdown_h2(tmp_path: Path, heading: str) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n\n"
        f"{heading}\n\n- Hidden pending note.\n",
        encoding="utf-8",
    )

    first_line = heading.splitlines()[0]
    expected = [f"  {changelog}: noncanonical bracketed CHANGELOG H2 {first_line!r}"]
    assert cvc.check_csharp_unreleased_structure(changelog) == expected
    for package in cvc.CSHARP_UNRELEASED_PACKAGES:
        assert cvc.check_release_unreleased(changelog, package) == expected


@pytest.mark.parametrize(
    "heading",
    [" ### VMx", "  ### VMx", "   ### VMx", "### V&#77;x"],
)
def test_csharp_release_gates_reject_indented_duplicate_package_heading(
    tmp_path: Path, heading: str
) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n"
        "### VMx\n\n"
        "### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        f"{heading}\n\n- Hidden core fix.\n\n"
        "## [3.22.1]\n\n- Tagged notes.\n",
        encoding="utf-8",
    )

    expected = [
        f"  {changelog}: [Unreleased] C# package sections must appear exactly once "
        "in VMx, VMx.Notifications, VMx.Extensions.DependencyInjection order"
    ]
    assert cvc.check_csharp_unreleased_structure(changelog) == expected
    assert cvc.check_release_unreleased(changelog, "VMx") == [
        f"  {changelog}: [Unreleased] expected exactly one VMx package section"
    ]


# ── in-development (== spec/VERSION) exemption ────────────────────────


def _make_repo_v3(tmp_path: Path) -> None:
    """Minimal repo at spec/VERSION 3.0.0 with a current 3.0.x row + a tagged 2.6.x row."""
    spec_dir = tmp_path / "spec"
    spec_dir.mkdir()
    (spec_dir / "VERSION").write_text("3.0.0\n", encoding="utf-8")

    (tmp_path / "compatibility-matrix.md").write_text(
        textwrap.dedent("""\
            # matrix

            ## 1. Matrix

            | spec  | csharp | python | typescript | swift          | rust |
            | ----- | ------ | ------ | ---------- | -------------- | ---- |
            | 3.0.x | 3.0.0  | 3.0.0  | 3.0.0      | 3.0.0 (subset) | —    |
            | 2.6.x | 2.6.0  | 2.6.0  | 2.6.0      | 2.6.0          | —    |
        """),
        encoding="utf-8",
    )

    cs_dir = tmp_path / "langs" / "csharp" / "src" / "VMx"
    cs_dir.mkdir(parents=True)
    (cs_dir / "VMx.csproj").write_text(
        "<Version>3.0.0</Version><MinSpecVersion>3.0.0</MinSpecVersion>",
        encoding="utf-8",
    )
    py_dir = tmp_path / "langs" / "python" / "src" / "vmx"
    py_dir.mkdir(parents=True)
    (py_dir / "__about__.py").write_text(
        '__version__ = "3.0.0"\n__min_spec_version__ = "3.0.0"\n',
        encoding="utf-8",
    )
    ts_dir = tmp_path / "langs" / "typescript"
    ts_dir.mkdir(parents=True)
    (ts_dir / "package.json").write_text(json.dumps({"version": "3.0.0"}), encoding="utf-8")
    ts_src = ts_dir / "src"
    ts_src.mkdir()
    (ts_src / "version.ts").write_text(
        'export const __minSpecVersion__ = "3.0.0";\n', encoding="utf-8"
    )
    swift_dir = tmp_path / "langs" / "swift" / "Sources" / "VMx"
    swift_dir.mkdir(parents=True)
    (swift_dir / "Version.swift").write_text(
        'static let current = "3.0.0"\nstatic let minSpecVersion = "3.0.0"\n',
        encoding="utf-8",
    )
    notes = "## [Unreleased]\n\n## [3.0.0]\n\n- Current release.\n"
    for flavor in ("csharp", "python", "typescript", "swift"):
        (tmp_path / "langs" / flavor / "CHANGELOG.md").write_text(notes, encoding="utf-8")


# Tags for the already-released 2.6.x row (everything EXCEPT the in-dev 3.0.0).
_TAGS_2_6_ONLY = {
    "csharp-v2.6.0",
    "python-v2.6.0",
    "typescript-v2.6.0",
    "swift-v2.6.0",
    "spec-v2.6.0",
    "v2.6.0",
}


def test_main_exits_zero_when_indev_version_untagged(tmp_path: Path, monkeypatch: object) -> None:
    """The current version (== spec/VERSION) needs no tag; absent 3.0.0 tags exit 0."""
    _make_repo_v3(tmp_path)
    import check_version_consistency as _cvc

    # Only the prior 2.6.x tags exist; NO v3.0.0 / spec-v3.0.0 / <flavor>-v3.0.0 tags.
    monkeypatch.setattr(_cvc, "get_git_tags", lambda _root: set(_TAGS_2_6_ONLY))
    rc = _cvc.main(["--repo-root", str(tmp_path)])
    assert rc == 0


def test_main_gates_the_vue_changelog_and_its_release_tag(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    _make_repo_v3(tmp_path)
    vue = tmp_path / "packages" / "vue"
    vue.mkdir(parents=True)
    (vue / "package.json").write_text('{"version": "0.1.0"}', encoding="utf-8")
    changelog = vue / "CHANGELOG.md"
    changelog.write_text("## [Unreleased]\n\n## [0.1.0]\n\n- First.\n", encoding="utf-8")
    monkeypatch.setattr(cvc, "get_git_tags", lambda _root: set(_TAGS_2_6_ONLY))
    args = ["--repo-root", str(tmp_path), "--release-tag", "vue-v0.1.0"]
    assert cvc.main(args) == 0
    capsys.readouterr()

    changelog.write_text(
        "## [Unreleased]\n\n- Pending.\n\n## [0.0.9]\n\n- Old.\n", encoding="utf-8"
    )
    assert cvc.main(args) == 1
    output = capsys.readouterr().out
    assert "  vue: CHANGELOG section '0.1.0' is missing for current version" in output
    assert f"  {changelog}: [Unreleased] contains substantive notes" in output


def test_main_exempts_independently_versioned_current_flavor(
    tmp_path: Path, monkeypatch: object
) -> None:
    """A current flavor may advance while its min-spec remains spec/VERSION."""
    _make_repo_v3(tmp_path)
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(
        matrix.read_text(encoding="utf-8").replace(
            "| 3.0.x | 3.0.0  | 3.0.0  | 3.0.0      | 3.0.0 (subset) |",
            "| 3.0.x | 3.0.0  | 3.0.0  | 3.0.0\u20133.1.0 | 3.0.0 (subset) |",
        ),
        encoding="utf-8",
    )
    package_json = tmp_path / "langs" / "typescript" / "package.json"
    package_json.write_text(json.dumps({"version": "3.1.0"}), encoding="utf-8")
    (tmp_path / "langs" / "typescript" / "CHANGELOG.md").write_text(
        "## [Unreleased]\n\n"
        "## [3.1.0]\n\n- Current release.\n\n"
        "## [3.0.0]\n\n- Earlier source history.\n",
        encoding="utf-8",
    )
    import check_version_consistency as _cvc

    monkeypatch.setattr(_cvc, "get_git_tags", lambda _root: set(_TAGS_2_6_ONLY))

    assert _cvc.main(["--repo-root", str(tmp_path)]) == 0


def test_main_exempts_untagged_source_history_in_current_row(
    tmp_path: Path, monkeypatch: object
) -> None:
    """Earlier untagged snapshots in the active row are source history, not releases."""
    _make_repo_v3(tmp_path)
    matrix = tmp_path / "compatibility-matrix.md"
    matrix.write_text(
        matrix.read_text(encoding="utf-8").replace(
            "| 3.0.x | 3.0.0  | 3.0.0  | 3.0.0      | 3.0.0 (subset) |",
            "| 3.0.x | 3.0.0\u20133.0.1 | 3.0.0 | 3.0.0 | 3.0.0 (subset) |",
        ),
        encoding="utf-8",
    )
    csproj = tmp_path / "langs" / "csharp" / "src" / "VMx" / "VMx.csproj"
    csproj.write_text(
        "<Version>3.0.1</Version><MinSpecVersion>3.0.0</MinSpecVersion>",
        encoding="utf-8",
    )
    (tmp_path / "langs" / "csharp" / "CHANGELOG.md").write_text(
        "## [Unreleased]\n\n"
        "## [3.0.1]\n\n- Current release.\n\n"
        "## [3.0.0]\n\n- Earlier source history.\n",
        encoding="utf-8",
    )
    import check_version_consistency as _cvc

    monkeypatch.setattr(_cvc, "get_git_tags", lambda _root: set(_TAGS_2_6_ONLY))

    assert _cvc.main(["--repo-root", str(tmp_path)]) == 0


def test_indev_tags_reported_separately() -> None:
    """The 3.0.0 (in-dev) gaps are carved out of enforced_missing in find_missing_tags."""
    rows = [
        {
            "spec_row": "3.0.x",
            "csharp": ["3.0.0"],
            "python": ["3.0.0"],
            "typescript": ["3.0.0"],
            "swift": ["3.0.0"],
        },
        {
            "spec_row": "2.6.x",
            "csharp": ["2.6.0"],
            "python": ["2.6.0"],
            "typescript": ["2.6.0"],
            "swift": ["2.6.0"],
        },
    ]
    missing = cvc.find_missing_tags("3.0.0", {}, rows, set(_TAGS_2_6_ONLY))
    # 3.0.0 tags are missing but identified as in-dev by _tag_version == spec/VERSION.
    indev = {t for t in missing if cvc._tag_version(t) == "3.0.0"}
    enforced = {t for t in missing if cvc._tag_version(t) != "3.0.0"}
    assert "spec-v3.0.0" in indev
    assert "v3.0.0" in indev
    assert "csharp-v3.0.0" in indev
    # The released 2.6.x row is fully tagged, so nothing else is missing.
    assert enforced == set()


def test_main_still_fails_when_non_current_2x_untagged(tmp_path: Path, monkeypatch: object) -> None:
    """In-dev 3.0.0 is exempt, but a non-current 2.6.x row with NO tags still exits 1."""
    _make_repo_v3(tmp_path)
    import check_version_consistency as _cvc

    # No tags at all: 3.0.0 gaps are exempt (in-dev) but the 2.6.x row is enforced.
    monkeypatch.setattr(_cvc, "get_git_tags", lambda _root: set())
    rc = _cvc.main(["--repo-root", str(tmp_path)])
    assert rc == 1


def test_react_changelog_section_is_required_for_the_current_version(tmp_path: Path) -> None:
    react = tmp_path / "packages/react"
    react.mkdir(parents=True)
    (react / "package.json").write_text('{"version": "0.1.2"}', encoding="utf-8")
    changelog = react / "CHANGELOG.md"

    changelog.write_text("## [Unreleased]\n\n## [0.1.1]\n\n- Old notes.\n", encoding="utf-8")
    assert cvc.check_react_changelog_section(tmp_path) == [
        "  react: CHANGELOG section '0.1.2' is missing for current version"
    ]

    changelog.write_text(
        "## [Unreleased]\n\n## [0.1.2]\n\n### Fixed\n\n- A fix.\n\n## [0.1.1]\n\n- Old.\n",
        encoding="utf-8",
    )
    assert cvc.check_react_changelog_section(tmp_path) == []


@pytest.mark.parametrize("version", ["Unreleased", "0.1.3-rc.1", "v0.1.3", "01.1.3"])
def test_react_changelog_check_requires_stable_semver_package_version(
    tmp_path: Path, version: str
) -> None:
    # #1401: "Unreleased" used to match the [Unreleased] section and pass.
    react = tmp_path / "packages/react"
    react.mkdir(parents=True)
    (react / "package.json").write_text(json.dumps({"version": version}), encoding="utf-8")
    (react / "CHANGELOG.md").write_text("## [Unreleased]\n\n- A note.\n", encoding="utf-8")

    assert cvc.check_react_changelog_section(tmp_path) == [
        f"  react: packages/react/package.json version={version!r} "
        "is not exact stable SemVer (X.Y.Z)"
    ]


@pytest.mark.parametrize(
    ("sections", "error"),
    [
        (
            "## [0.1.1]\n\n- Older.\n\n## [0.1.2]\n\n- Current.\n",
            "first react version '0.1.1' != manifest version '0.1.2'",
        ),
        (
            "## [0.1.3]\n\n- Newer.\n\n## [0.1.2]\n\n- Current.\n",
            "first react version '0.1.3' != manifest version '0.1.2'",
        ),
        (
            "## [0.1.2]\n\n- Current.\n\n## [0.1.0]\n\n- Oldest.\n\n## [0.1.1]\n\n- Older.\n",
            "react CHANGELOG versions are not strictly descending at '0.1.0', '0.1.1'",
        ),
    ],
    ids=["older-above-current", "newer-than-package-json", "older-sections-out-of-order"],
)
def test_react_changelog_versions_start_current_and_descend(
    tmp_path: Path, sections: str, error: str
) -> None:
    # #786: the flavor CHANGELOG order rule applies to the React adapter too.
    react = tmp_path / "packages/react"
    react.mkdir(parents=True)
    (react / "package.json").write_text('{"version": "0.1.2"}', encoding="utf-8")
    changelog = react / "CHANGELOG.md"
    changelog.write_text(f"## [Unreleased]\n\n{sections}", encoding="utf-8")

    assert cvc.check_react_changelog_section(tmp_path) == [f"  {changelog}: {error}"]


def test_check_react_example_locks_reports_stale_adapter_version(tmp_path: Path) -> None:
    lock_path = tmp_path / cvc.REACT_EXAMPLE_LOCKS[0]
    lock_path.parent.mkdir(parents=True)
    lock_path.write_text(
        json.dumps(
            {
                "packages": {
                    "node_modules/@thekaveh/vmx-react": {
                        "version": "0.1.0",
                        "resolved": "file:../../../../packages/react",
                    }
                }
            }
        ),
        encoding="utf-8",
    )

    issues = cvc.check_react_example_locks(tmp_path, "0.1.1")

    assert len(issues) == 1
    assert "@thekaveh/vmx-react" in issues[0]
    assert "0.1.0" in issues[0]
    assert cvc.check_react_example_locks(tmp_path, "0.1.0") == []


def test_typescript_example_locks_include_the_integration_recipes() -> None:
    assert (
        Path("examples/typescript/integration-recipes/package-lock.json")
        in cvc.TYPESCRIPT_EXAMPLE_LOCKS
    )


# ── check_unreleased_source_placement (#1337) ─────────────────────────


def _write_changelog(root: Path, flavor: str, text: str) -> None:
    path = root / "langs" / flavor / "CHANGELOG.md"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def test_unreleased_notes_are_rejected_while_the_source_version_is_unreleased(
    tmp_path: Path,
) -> None:
    _write_changelog(
        tmp_path,
        "python",
        "## [Unreleased]\n\n- Pending note.\n\n## [1.1.0] — unreleased source version\n\n- Bump.\n",
    )

    issues = cvc.check_unreleased_source_placement(tmp_path, {"python": {"version": "1.1.0"}})

    assert issues == [
        "  python: [Unreleased] has notes, but [1.1.0] is an unreleased source version; "
        "record them in that section"
    ]


def test_unreleased_notes_are_allowed_after_the_current_version_is_released(
    tmp_path: Path,
) -> None:
    _write_changelog(
        tmp_path,
        "rust",
        "## [Unreleased]\n\n- Pending note.\n\n## [0.2.0] — 2026-01-02\n\n- Release.\n",
    )

    assert cvc.check_unreleased_source_placement(tmp_path, {"rust": {"version": "0.2.0"}}) == []


def test_unreleased_placement_scopes_each_csharp_package(tmp_path: Path) -> None:
    manifests = {
        "csharp": {"version": "3.1.0", "package_id": "VMx"},
        "csharp/VMx.Notifications": {"version": "1.2.0", "package_id": "VMx.Notifications"},
        "csharp/VMx.Extensions.DependencyInjection": {
            "version": "2.1.1",
            "package_id": "VMx.Extensions.DependencyInjection",
        },
    }
    head = "## [Unreleased]\n\n### VMx\n\n{core}### VMx.Notifications\n\n{notifications}"
    tail = (
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.1.0] — unreleased source version\n\n- Core.\n\n"
        "## [VMx.Notifications 1.2.0] — unreleased source version\n\n- Notifications.\n\n"
        "## [VMx.Extensions.DependencyInjection 2.1.1] — 2026-01-01\n\n- DI.\n"
    )
    _write_changelog(tmp_path, "csharp", head.format(core="", notifications="") + tail)
    assert cvc.check_unreleased_source_placement(tmp_path, manifests) == []

    _write_changelog(
        tmp_path, "csharp", head.format(core="", notifications="- Pending.\n\n") + tail
    )
    assert cvc.check_unreleased_source_placement(tmp_path, manifests) == [
        "  csharp/VMx.Notifications: [Unreleased] VMx.Notifications has notes, but "
        "[VMx.Notifications 1.2.0] is an unreleased source version; record them in that section"
    ]

    _write_changelog(
        tmp_path, "csharp", head.format(core="- Pending.\n\n", notifications="") + tail
    )
    assert cvc.check_unreleased_source_placement(tmp_path, manifests) == [
        "  csharp: [Unreleased] VMx has notes, but [3.1.0] is an unreleased source version; "
        "record them in that section"
    ]


def test_unreleased_placement_covers_the_react_adapter(tmp_path: Path) -> None:
    react = tmp_path / "packages" / "react"
    react.mkdir(parents=True)
    (react / "package.json").write_text('{"version": "0.2.0"}', encoding="utf-8")
    changelog = react / "CHANGELOG.md"
    changelog.write_text(
        "## [Unreleased]\n\n- Pending note.\n\n## [0.2.0] - unreleased source version\n\n- Bump.\n",
        encoding="utf-8",
    )

    assert cvc.check_unreleased_source_placement(tmp_path, {}) == [
        "  react: [Unreleased] has notes, but [0.2.0] is an unreleased source version; "
        "record them in that section"
    ]

    changelog.write_text(
        "## [Unreleased]\n\n- Pending note.\n\n## [0.2.0] - 2026-01-02\n\n- Release.\n",
        encoding="utf-8",
    )
    assert cvc.check_unreleased_source_placement(tmp_path, {}) == []


def test_repository_changelogs_follow_the_placement_rule() -> None:
    root = Path(__file__).resolve().parents[2]
    manifests = cvc.collect_manifests(root)

    assert cvc.check_unreleased_source_placement(root, manifests) == []


_BREAKING_CHANGELOG = (
    "## [Unreleased]\n\n## [3.30.0] — unreleased source version\n\n### Changed\n\n"
    "- **BREAKING:** A source break.\n\n## [3.23.1]\n\n- Tagged notes.\n"
)


def test_python_release_with_breaking_entries_needs_a_major(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(_BREAKING_CHANGELOG, encoding="utf-8")

    assert cvc.check_release_breaking_major(
        changelog, "python-v3.30.0", {"python-v3.23.1", "python-v3.30.0"}
    ) == [
        f"  {changelog}: python-v3.30.0 keeps the major version of python-v3.23.1, "
        "but its notes hold **BREAKING:** entries in [3.30.0]; "
        "README §6.1 and ADR-0231 require a major version"
    ]


def test_python_major_release_with_breaking_entries_passes(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(
        _BREAKING_CHANGELOG.replace("## [3.30.0]", "## [4.0.0]\n\n- Release.\n\n## [3.30.0]"),
        encoding="utf-8",
    )

    assert cvc.check_release_breaking_major(changelog, "python-v4.0.0", {"python-v3.23.1"}) == []


def test_python_release_without_breaking_entries_passes(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(_BREAKING_CHANGELOG.replace("**BREAKING:** ", ""), encoding="utf-8")

    assert cvc.check_release_breaking_major(changelog, "python-v3.30.0", {"python-v3.23.1"}) == []


def test_python_breaking_entry_in_an_older_release_is_ignored(tmp_path: Path) -> None:
    changelog = tmp_path / "CHANGELOG.md"
    changelog.write_text(_BREAKING_CHANGELOG, encoding="utf-8")

    assert (
        cvc.check_release_breaking_major(
            changelog, "python-v3.30.1", {"python-v3.23.1", "python-v3.30.0"}
        )
        == []
    )


# ── check_dated_changelog_headings (#1819) ────────────────────────────


def test_dated_heading_without_a_tag_is_rejected(tmp_path: Path) -> None:
    _write_changelog(
        tmp_path,
        "rust",
        "## [Unreleased]\n\n## [0.3.0] — unreleased source version\n\n- Next.\n\n"
        "## [0.2.0] — 2026-01-02\n\n- Old.\n",
    )
    manifests = {"rust": {"version": "0.3.0", "tag_prefix": "rust"}}

    assert cvc.check_dated_changelog_headings(tmp_path, manifests, set()) == [
        "  langs/rust/CHANGELOG.md:7: [0.2.0] is dated 2026-01-02, but tag rust-v0.2.0 does "
        "not exist; write '## [0.2.0] — source version of 2026-01-02, not tagged'"
    ]
    assert cvc.check_dated_changelog_headings(tmp_path, manifests, {"rust-v0.2.0"}) == []


def test_dated_heading_of_the_current_version_is_exempt(tmp_path: Path) -> None:
    _write_changelog(
        tmp_path,
        "python",
        "## [Unreleased]\n\n## [1.1.0] — 2026-01-03\n\n- Release prep.\n\n"
        "## [1.0.0] — source version of 2026-01-01, not tagged\n\n- Old.\n",
    )
    manifests = {"python": {"version": "1.1.0", "tag_prefix": "python"}}

    assert cvc.check_dated_changelog_headings(tmp_path, manifests, set()) == []


def test_dated_csharp_companion_heading_uses_its_tag_prefix(tmp_path: Path) -> None:
    _write_changelog(
        tmp_path,
        "csharp",
        "## [Unreleased]\n\n### VMx\n\n### VMx.Notifications\n\n"
        "### VMx.Extensions.DependencyInjection\n\n"
        "## [3.1.0] — unreleased source version\n\n- Core.\n\n"
        "## [VMx.Notifications 1.2.0] — 2026-01-01\n\n- Notifications.\n",
    )
    manifests = {
        "csharp": {"version": "3.1.0", "package_id": "VMx", "tag_prefix": "csharp"},
        "csharp/VMx.Notifications": {
            "version": "1.3.0",
            "package_id": "VMx.Notifications",
            "tag_prefix": "csharp-notifications",
        },
    }

    assert cvc.check_dated_changelog_headings(tmp_path, manifests, set()) == [
        "  langs/csharp/CHANGELOG.md:13: [VMx.Notifications 1.2.0] is dated 2026-01-01, but "
        "tag csharp-notifications-v1.2.0 does not exist; write "
        "'## [VMx.Notifications 1.2.0] — source version of 2026-01-01, not tagged'"
    ]
    tags = {"csharp-notifications-v1.2.0"}
    assert cvc.check_dated_changelog_headings(tmp_path, manifests, tags) == []


def test_dated_react_heading_uses_the_ascii_separator(tmp_path: Path) -> None:
    react = tmp_path / "packages" / "react"
    react.mkdir(parents=True)
    (react / "package.json").write_text('{"version": "0.2.0"}', encoding="utf-8")
    (react / "CHANGELOG.md").write_text(
        "## [Unreleased]\n\n## [0.2.0] - 2026-01-02\n\n- Release prep.\n\n"
        "## [0.1.0] - 2026-01-01\n\n- Old.\n",
        encoding="utf-8",
    )

    assert cvc.check_dated_changelog_headings(tmp_path, {}, set()) == [
        "  packages/react/CHANGELOG.md:7: [0.1.0] is dated 2026-01-01, but tag react-v0.1.0 "
        "does not exist; write '## [0.1.0] - source version of 2026-01-01, not tagged'"
    ]
