"""Keep CONTRIBUTING §2.6 in step with the `coverage` job of conformance.yml (#1820).

The coverage job runs its check steps in CI. CONTRIBUTING §2.6 gives the local command
for each of them, so a contributor runs the same checks before pushing. The test reads
the step names of the job. It fails when a check step has no entry in CHECK_COMMANDS,
when an entry names a step the job no longer has, when a mapped command is not in its
step's run text, or when a mapped command is missing from §2.6. Only run text counts:
a commented-out step or command in the workflow is not a step.
"""

from __future__ import annotations

import re
from pathlib import Path

from .workflow_jobs import run_commands, workflow_job

ROOT = Path(__file__).resolve().parents[2]
CONFORMANCE = ROOT / ".github/workflows/conformance.yml"
CONTRIBUTING = ROOT / "CONTRIBUTING.md"
COVERAGE_JOB = "coverage"
GUIDE_SECTION = "### 2.6 Cross-cutting"

# The setup steps of the job. §2.6 states their effect in prose (the sync, the interpreter
# check and the uv and tag preconditions), so they need no command of their own.
SETUP_STEPS = frozenset(
    {
        "Install uv",
        "Set up Python",
        "Sync Python dependencies (for pytest)",
        "Assert tools Python identity",
    }
)

_WRAPPER = (
    "uv --project langs/python run python "
    "tools/check-python-interpreter.py --venv langs/python/.venv --"
)
_MDFORMAT_EXCLUDE = (
    r"grep -Ev '^(docs/content/architecture/lifecycle-messaging\.md|"
    r"docs/content/examples/rust-tui-notes-showcase\.md|"
    r"docs/content/primitives/(command-families|services-messages-dispatching)\.md|"
    r"docs/content/primitives/viewmodel-families/(composite-family|forwarding-wrapper-family"
    r"|hierarchical-family)\.md|"
    r"docs/content/primitives/viewmodel-families/specialized/"
    r"(confirmation-vm|discriminator-vm|form-vm|modal-vm|notification-vm)\.md)$'"
)


def _tool(arguments: str) -> str:
    """The CI form of a Python tool command: the interpreter wrapper, then the arguments."""
    return f"{_WRAPPER} {arguments}"


# Check step name -> the commands that CONTRIBUTING §2.6 must give for it. Each command
# must also occur in the step's own run text, so a CI command that changes and is not
# recorded here fails the test as well.
CHECK_COMMANDS: dict[str, tuple[str, ...]] = {
    "Ruff lint tools/": (_tool("-m ruff check --config langs/python/pyproject.toml tools/"),),
    "Ruff format check tools/": (
        _tool("-m ruff format --check --config langs/python/pyproject.toml tools/"),
    ),
    "Ruff lint and format check benchmarks/python/": (
        _tool("-m ruff check --config langs/python/pyproject.toml benchmarks/python/"),
        _tool("-m ruff format --check --config langs/python/pyproject.toml benchmarks/python/"),
    ),
    "Ruff lint and format check starters/python-console/": (
        _tool(
            "-m ruff check --config langs/python/pyproject.toml "
            "--config \"lint.isort.known-first-party = ['notes_app']\" "
            "--config \"lint.isort.known-third-party = ['vmx']\" starters/python-console/"
        ),
        _tool(
            "-m ruff format --check --config langs/python/pyproject.toml starters/python-console/"
        ),
    ),
    "Mypy tools/ and scripts/docs/": (
        _tool("-m mypy --config-file tools/mypy.ini tools scripts/docs"),
    ),
    "Run tool's own unit tests": (_tool("-m pytest tools/tests/ -v"),),
    "Check uv and docs locks against their regeneration commands": (
        _tool("tools/check-dependency-locks.py"),
    ),
    "Check version consistency": (
        "uv --project langs/python run --locked --no-default-groups --group tools python "
        "tools/check-python-interpreter.py --venv langs/python/.venv -- "
        "tools/check-version-consistency.py",
    ),
    "Validate canonical fixture contracts": (_tool("tools/check-fixture-contracts.py"),),
    "Check workflow pin inventory": (_tool("tools/check-workflow-pins.py"),),
    "Check fixture copies against spec/fixtures": (_tool("tools/check-fixture-sync.py"),),
    "Check TypeScript schema sync": (_tool("tools/check-typescript-schema-sync.py"),),
    "mdformat check (spec/ + docs/ + CHANGELOGs)": (
        "git ls-files 'spec/*.md' 'docs/*.md'",
        _MDFORMAT_EXCLUDE,
        "python tools/check-python-interpreter.py --tool-context -- -m mdformat --check",
    ),
    "Enforce conformance coverage (csharp + python + typescript + swift + rust)": (
        _tool(
            "tools/check-conformance-coverage.py --require csharp --require python "
            "--require typescript --require swift --require rust"
        ),
    ),
    "Check conformance catalog structure": (_tool("tools/check-conformance-catalog.py"),),
}


def _check_steps(workflow: str) -> dict[str, str]:
    """Map each named step of the coverage job to its text, YAML comment lines removed."""
    job = workflow_job(workflow, COVERAGE_JOB)
    parts = re.split(r"(?m)^      - name: (.+)$", job)
    names = parts[1::2]
    assert len(names) == len(set(names)), f"duplicate step names in the coverage job: {names}"
    return dict(zip(names, parts[2::2], strict=True))


def test_every_check_step_of_the_coverage_job_has_a_local_command() -> None:
    steps = set(_check_steps(CONFORMANCE.read_text(encoding="utf-8")))
    checks = set(CHECK_COMMANDS)

    unmapped = sorted(steps - SETUP_STEPS - checks)
    stale = sorted((checks | SETUP_STEPS) - steps)
    assert not unmapped and not stale, {"no entry for step": unmapped, "names no step": stale}


def test_each_local_command_is_a_live_command_of_its_step() -> None:
    steps = _check_steps(CONFORMANCE.read_text(encoding="utf-8"))
    stale = [
        f"{name}: {command}"
        for name, commands in CHECK_COMMANDS.items()
        for command in commands
        if command not in "\n".join(run_commands(steps.get(name, "")))
    ]
    assert not stale, stale


def test_contributing_section_2_6_gives_the_command_of_each_check_step() -> None:
    guide = CONTRIBUTING.read_text(encoding="utf-8")
    assert GUIDE_SECTION in guide, f"CONTRIBUTING has no {GUIDE_SECTION!r} heading"
    section = guide.split(GUIDE_SECTION, maxsplit=1)[1].split("\n### ", maxsplit=1)[0]

    missing = [
        f"{name}: {command}"
        for name, commands in CHECK_COMMANDS.items()
        for command in commands
        if command not in section
    ]
    assert not missing, missing


def test_a_commented_out_check_step_is_not_counted() -> None:
    workflow = (
        "\njobs:\n"
        "  coverage:\n"
        "    steps:\n"
        "      - name: Check fixture copies against spec/fixtures\n"
        "        run: x\n"
        "      # - name: Commented out\n"
        "      #   run: tools/new-check.py\n"
    )
    assert list(_check_steps(workflow)) == ["Check fixture copies against spec/fixtures"]
