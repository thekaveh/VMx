"""Audit each dependency lock once per pull request, in security-audit.yml (#1831).

`security-audit.yml` runs on every pull request and its `required: security` job needs
every audit job, so a flavor workflow that audits a lock again adds a registry request
that can fail and a second audit level for the same lock. `release.yml` (release tags)
and `wiki.yml` (pushes to main) keep their own audits; neither runs on a pull request.
"""

from __future__ import annotations

import re
import subprocess
from pathlib import Path

from .workflow_jobs import run_commands, workflow_job

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github/workflows"
SECURITY = WORKFLOWS / "security-audit.yml"
OWN_AUDITS = frozenset({"security-audit.yml", "release.yml", "wiki.yml"})
AUDIT_COMMAND = re.compile(r"npm audit|cargo audit|cargo-audit|pip_audit|pip-audit")


def _tracked(*patterns: str) -> list[str]:
    result = subprocess.run(
        ["git", "ls-files", *patterns],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
        timeout=60,
    )
    return result.stdout.split()


def _matrix_entries(job: str) -> set[str]:
    return set(re.findall(r"(?m)^          - (\S+)$", job))


def test_no_other_workflow_runs_an_advisory_audit() -> None:
    found = [
        f"{path.name}: {command}"
        for path in sorted(WORKFLOWS.glob("*.yml"))
        if path.name not in OWN_AUDITS
        for command in run_commands(path.read_text(encoding="utf-8"))
        if AUDIT_COMMAND.search(command)
    ]
    assert not found, found


def test_security_audit_names_every_tracked_lock() -> None:
    workflow = SECURITY.read_text(encoding="utf-8")
    npm = _matrix_entries(workflow_job(workflow, "npm"))
    python = _matrix_entries(workflow_job(workflow, "python"))
    cargo = "\n".join(run_commands(workflow_job(workflow, "cargo")))
    docs = "\n".join(run_commands(workflow_job(workflow, "docs")))

    missing = [lock for lock in _tracked("*package-lock.json") if str(Path(lock).parent) not in npm]
    missing += [lock for lock in _tracked("*uv.lock") if str(Path(lock).parent) not in python]
    missing += [
        lock
        for lock in _tracked("*Cargo.lock")
        if f"cargo audit --file {lock} --deny warnings" not in cargo
    ]
    if "pip install --require-hashes -r docs/requirements.txt" not in docs:
        missing.append("docs/requirements.txt")
    assert not missing, missing


def test_security_audit_uses_one_npm_level_and_installs_cargo_audit_once() -> None:
    workflow = SECURITY.read_text(encoding="utf-8")
    commands = "\n".join(run_commands(workflow))

    assert set(re.findall(r"--audit-level=(\w+)", commands)) == {"low"}
    assert commands.count("cargo install cargo-audit") == 1
