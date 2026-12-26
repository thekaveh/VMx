"""Release gates of the Vue adapter: version checks and the packed consumer (#394)."""

import sys
from pathlib import Path

import check_version_consistency as cvc
import pytest
import smoke_vue_consumer as smoke

from .workflow_jobs import run_commands, workflow_job

ROOT = Path(__file__).resolve().parents[2]


def _adapter(root: Path, version: str, changelog: str) -> None:
    vue = root / "packages/vue"
    vue.mkdir(parents=True)
    (vue / "package.json").write_text(f'{{"version": "{version}"}}', encoding="utf-8")
    (vue / "CHANGELOG.md").write_text(changelog, encoding="utf-8")


def test_vue_tags_map_to_the_vue_adapter() -> None:
    assert cvc.release_flavor("vue-v0.1.0") == "vue"


def test_vue_changelog_section_is_required_for_the_current_version(tmp_path: Path) -> None:
    _adapter(tmp_path, "0.1.1", "## [Unreleased]\n\n## [0.1.0]\n\n- Old notes.\n")
    assert cvc.check_react_changelog_section(tmp_path, "vue") == [
        "  vue: CHANGELOG section '0.1.1' is missing for current version"
    ]


def test_vue_changelog_section_with_notes_passes(tmp_path: Path) -> None:
    _adapter(tmp_path, "0.1.0", "## [Unreleased]\n\n## [0.1.0]\n\n### Added\n\n- First.\n")
    assert cvc.check_react_changelog_section(tmp_path, "vue") == []


def test_vue_unreleased_notes_belong_in_the_unreleased_source_version(tmp_path: Path) -> None:
    _adapter(
        tmp_path,
        "0.1.0",
        "## [Unreleased]\n\n- Misplaced.\n\n## [0.1.0] - unreleased source version\n\n- First.\n",
    )
    assert cvc.check_unreleased_source_placement(tmp_path, {}) == [
        "  vue: [Unreleased] has notes, but [0.1.0] is an unreleased source version; "
        "record them in that section"
    ]


def test_vue_dated_heading_needs_its_tag(tmp_path: Path) -> None:
    _adapter(tmp_path, "0.1.1", "## [0.1.0] - 2026-12-20\n\n- First.\n")
    assert cvc.check_dated_changelog_headings(tmp_path, {}, set()) == [
        "  packages/vue/CHANGELOG.md:1: [0.1.0] is dated 2026-12-20, but tag vue-v0.1.0 "
        "does not exist; write '## [0.1.0] - source version of 2026-12-20, not tagged'"
    ]


def test_vue_current_version_may_be_dated_before_its_tag(tmp_path: Path) -> None:
    _adapter(tmp_path, "0.1.0", "## [0.1.0] - 2026-12-20\n\n- First.\n")
    assert cvc.check_dated_changelog_headings(tmp_path, {}, set()) == []


def test_ci_verifies_packed_consumers_at_the_vue_floor_and_the_tested_vue() -> None:
    workflow = (ROOT / ".github/workflows/typescript.yml").read_text(encoding="utf-8")
    commands = "\n".join(run_commands(workflow_job(workflow, "vue"))) + "\n"
    build = commands.index("npm run build --prefix packages/vue\n")
    assert build < commands.index("python3 tools/smoke-vue-consumer.py --vue 3.5.0\n")
    assert 'require("./packages/vue/node_modules/vue/package.json").version' in commands


@pytest.mark.parametrize(("copies", "expected"), [(1, 0), (2, 1)])
def test_packed_consumer_needs_one_copy_of_each_peer(
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    copies: int,
    expected: int,
) -> None:
    def fake_run(command: list[str], cwd: Path, _cache: Path) -> str:
        if command[:2] != ["npm", "ls"]:
            return ""
        roots = [cwd, cwd / "node_modules/other"][:copies]
        return "".join(f"{root}/node_modules/{command[2]}\n" for root in roots)

    monkeypatch.setattr(smoke, "run", fake_run)
    monkeypatch.setattr(smoke, "pack", lambda package, work: work / f"{package.name}.tgz")
    monkeypatch.setattr(sys, "argv", ["smoke-vue-consumer.py"])
    assert smoke.main() == expected
    assert ("expected one installed copy of vue" in capsys.readouterr().out) == (expected == 1)
