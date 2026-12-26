"""Contract tests for the Vue adapter release jobs in release.yml (#394)."""

import os
import subprocess
import textwrap
from pathlib import Path

from .workflow_jobs import run_commands, workflow_job

ROOT = Path(__file__).resolve().parents[2]
RELEASE = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")


def test_vue_tags_start_the_release_workflow() -> None:
    assert '      - "vue-v*"\n' in RELEASE


def test_vue_build_runs_every_gate_before_packing() -> None:
    commands = "\n".join(run_commands(workflow_job(RELEASE, "vue-build"))) + "\n"
    pack = commands.index("npm pack --pack-destination /tmp/npm-release\n")
    for gate in (
        'npm view "@thekaveh/vmx@${core_range}" version --json',
        "npm run check:deps --prefix packages/vue\n",
        "npm audit --prefix packages/vue --package-lock-only --omit=dev --audit-level=low\n",
        "npm run typecheck --prefix packages/vue\n",
        "npm run lint --prefix packages/vue\n",
        "npm test --prefix packages/vue\n",
        "npm run build --prefix packages/vue\n",
        "python3 tools/check-vue-package.py\n",
        "python3 tools/smoke-vue-consumer.py --vue 3.5.0\n",
        "python3 tools/smoke-vue-consumer.py --vue 3.5.47\n",
    ):
        assert gate in commands[:pack], gate
    tarball = "/tmp/npm-release/thekaveh-vmx-vue-${GITHUB_REF#refs/tags/vue-v}.tgz"
    assert f'test -f "{tarball}"' in commands[pack:]


def test_vue_publish_uses_its_own_environment_and_the_checked_tarball() -> None:
    publish = workflow_job(RELEASE, "vue-publish")
    assert "    needs: [vue-build, release-metadata]\n" in publish
    assert "      name: npm-vue\n" in publish
    assert 'test "$identity" = "@thekaveh/vmx-vue@${version}"' in publish


def test_vue_release_notes_follow_public_verification() -> None:
    verification = workflow_job(RELEASE, "vue-verify-published")
    assert "    needs: vue-publish\n" in verification
    assert 'vue: ["3.5.0", "3.5.47"]' in verification
    assert "useVmProperty" in verification
    assert "    needs: vue-verify-published\n" in workflow_job(RELEASE, "vue-release-notes")


def test_vue_release_is_titled_and_named_after_its_tag(tmp_path: Path) -> None:
    # test_release_notes_extraction.py runs the same step for the extracted notes.
    changelog = tmp_path / "packages/vue/CHANGELOG.md"
    changelog.parent.mkdir(parents=True)
    changelog.write_text("# Changelog\n\n## [0.1.0] - 2026-12-03\n\n### Added\n\n- First.\n")
    (tmp_path / "tools").mkdir()
    awk = (ROOT / "tools/extract-release-notes.awk").read_bytes()
    (tmp_path / "tools/extract-release-notes.awk").write_bytes(awk)
    gh = tmp_path / "bin/gh"
    gh.parent.mkdir()
    gh.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$RUNNER_TEMP/gh-arguments.txt"\n')
    gh.chmod(0o755)
    job = workflow_job(RELEASE, "vue-release-notes")
    script = textwrap.dedent(job.split("        run: |\n", 1)[1])
    script = script.replace("/tmp/vue-release-notes.md", '"$RUNNER_TEMP/vue-release-notes.md"')
    result = subprocess.run(
        ["bash", "-euo", "pipefail", "-c", script],
        cwd=tmp_path,
        env={
            "PATH": str(gh.parent) + os.pathsep + os.defpath,
            "RUNNER_TEMP": str(tmp_path),
            "GITHUB_REF": "refs/tags/vue-v0.1.0",
            "GITHUB_REF_NAME": "vue-v0.1.0",
            "GITHUB_SHA": "a" * 40,
        },
        text=True,
        capture_output=True,
        timeout=15,
    )
    assert result.returncode == 0, result.stderr
    arguments = (tmp_path / "gh-arguments.txt").read_text().splitlines()
    assert arguments == [
        "release",
        "create",
        "vue-v0.1.0",
        "--title",
        "Vue adapter v0.1.0 (npm)",
        "--notes-file",
        str(tmp_path / "vue-release-notes.md"),
        "--target",
        "a" * 40,
    ]
