"""Each example's declared runtime floor runs in CI (#2576).

The Python examples declare `requires-python = ">=3.10"` and the TypeScript examples
declare `"node": "^20.19.0 || ^22.13.0 || >=24.0.0"`, while their main jobs install
Python 3.12 and Node 24. The `example-floor` jobs run each example on each floor.
The Node 20.19.0 job runs no test, because vitest 5 does not support Node 20 (#3005).
"""

from __future__ import annotations

import json
import re
from pathlib import Path

from .workflow_jobs import run_commands, workflow_job

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github/workflows"
PYTHON_EXAMPLES = (
    "examples/python",
    "examples/python/textual/notes_showcase",
    "examples/python/textual/inspector",
    "examples/python/nicegui/notes_showcase",
)
NODE_EXAMPLES = (
    "examples/typescript/console/hello-vmx",
    "examples/typescript/react/notes-showcase",
    "examples/typescript/integration-recipes",
)


def test_python_examples_run_on_their_declared_floor() -> None:
    job = workflow_job((WORKFLOWS / "python.yml").read_text(encoding="utf-8"), "example-floor")
    commands = "\n".join(run_commands(job)) + "\n"
    for project in PYTHON_EXAMPLES:
        manifest = (ROOT / project / "pyproject.toml").read_text(encoding="utf-8")
        match = re.search(r'^requires-python = ">=(\d+\.\d+)"$', manifest, re.MULTILINE)
        assert match is not None, project
        floor = match.group(1)
        assert f'python-version: "{floor}"' in job, project
        assert f"uv python install {floor}\n" in commands, project
        assert f"uv sync --locked --directory {project}\n" in commands, project
        readme = (ROOT / project / "README.md").read_text(encoding="utf-8")
        assert f"Python {floor} or later" in readme, project


def test_node_examples_run_on_each_declared_floor() -> None:
    job = workflow_job((WORKFLOWS / "typescript.yml").read_text(encoding="utf-8"), "example-floor")
    commands = "\n".join(run_commands(job)) + "\n"
    matrix = re.search(r"node-version: \[(.*)\]", job)
    assert matrix is not None
    for project in NODE_EXAMPLES:
        engines = json.loads((ROOT / project / "package.json").read_text(encoding="utf-8"))
        floors = re.findall(r"\^(\d+\.\d+\.\d+)", engines["engines"]["node"])
        assert floors, project
        for floor in floors:
            assert f'"{floor}"' in matrix.group(1), (project, floor)
        assert f"npm ci --prefix {project}\n" in commands, project
