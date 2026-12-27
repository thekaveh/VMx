"""Contract tests for the scheduled docs-drift workflow (#1873)."""

from __future__ import annotations

from pathlib import Path

from .workflow_jobs import run_commands, workflow_job

REPO_ROOT = Path(__file__).resolve().parents[2]


def _workflow(name: str) -> str:
    return (REPO_ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8")


def test_docs_drift_runs_on_schedule_and_by_hand_only() -> None:
    text = _workflow("docs-drift.yml")
    on_block = text.split("\non:\n", 1)[1].split("\npermissions:", 1)[0]
    assert "schedule:" in on_block
    assert "workflow_dispatch:" in on_block
    assert "push:" not in on_block
    assert "pull_request:" not in on_block
    assert "\npermissions:\n  contents: read\n  actions: read\n\n" in text
    assert "write" not in text


def test_docs_drift_jobs_are_bounded_and_read_the_right_workflows() -> None:
    text = _workflow("docs-drift.yml")
    for job in ("site", "wiki"):
        assert "timeout-minutes:" in workflow_job(text, job)

    site = "\n".join(run_commands(workflow_job(text, "site")))
    assert "check_deployed site --workflow docs.yml" in site

    wiki_job = workflow_job(text, "wiki")
    wiki = "\n".join(run_commands(wiki_job))
    assert "check_deployed expected --workflow wiki.yml" in wiki
    assert "ref: ${{ steps.expected.outputs.sha }}" in wiki_job
    assert '--wiki --revision "${{ steps.expected.outputs.sha }}"' in wiki
    assert "push_wiki --check-published" in wiki


def test_no_other_workflow_mentions_docs_drift() -> None:
    for path in (REPO_ROOT / ".github" / "workflows").glob("*.yml"):
        if path.name != "docs-drift.yml":
            assert "docs-drift" not in path.read_text(encoding="utf-8"), path.name


def test_docs_drift_fails_the_step_when_the_lookup_fails() -> None:
    wiki = "\n".join(run_commands(workflow_job(_workflow("docs-drift.yml"), "wiki")))
    assert 'sha="$(python -m scripts.docs.check_deployed expected --workflow wiki.yml)"' in wiki
    assert 'echo "sha=$(' not in _workflow("docs-drift.yml")


def test_docs_workflow_rebuilds_the_site_after_the_docs_gate() -> None:
    build = "\n".join(run_commands(workflow_job(_workflow("docs.yml"), "build")))
    gate = build.index("make docs-check")
    rebuild = build.index("python -m scripts.docs.build_docs --site")
    stamp = build.index('test "$(cat site/revision.txt)" = "$GITHUB_SHA"')
    assert gate < rebuild < stamp
