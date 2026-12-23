"""The docs Makefile targets run MkDocs through the selected interpreter (#1736).

`make docs-check PYTHON=<venv python>` must run every MkDocs step with that
interpreter, so a recipe line that calls `mkdocs` must start with
`$(PYTHON) -m mkdocs`. A bare `mkdocs` resolves on PATH instead.
"""

import re
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_MAKEFILE = _REPO_ROOT / "Makefile"
_DOCS_TARGETS = ("docs-build", "docs-check", "docs-number", "docs-serve", "docs-wiki")
_TARGET_LINE = re.compile(r"^([A-Za-z][\w-]*):\s*$")


def _recipes() -> dict[str, list[str]]:
    recipes: dict[str, list[str]] = {}
    target: str | None = None
    for line in _MAKEFILE.read_text(encoding="utf-8").splitlines():
        header = _TARGET_LINE.match(line)
        if header is not None:
            target = header.group(1)
            recipes.setdefault(target, [])
        elif line.startswith("\t") and target is not None:
            recipes[target].append(line[1:])
        elif line.strip() == "":
            continue
        else:
            target = None
    return recipes


def test_docs_targets_run_mkdocs_through_python() -> None:
    recipes = _recipes()

    for target in _DOCS_TARGETS:
        assert target in recipes, f"Makefile has no {target} target"
        for command in recipes[target]:
            if "mkdocs" in command:
                assert command.startswith("$(PYTHON) -m mkdocs "), (
                    f"{target} runs MkDocs without $(PYTHON) -m: {command}"
                )


def test_docs_targets_run_every_command_through_python() -> None:
    recipes = _recipes()

    for target in _DOCS_TARGETS:
        assert target in recipes, f"Makefile has no {target} target"
        for command in recipes[target]:
            assert command.startswith("$(PYTHON) "), (
                f"{target} runs a command without $(PYTHON): {command}"
            )
