"""Test config for tools/. Adjusts sys.path so the script under test is importable."""

import importlib.util
import re
import sys
from importlib import metadata
from pathlib import Path

import pytest

# Add tools/ to sys.path so we can import check_conformance_coverage and the shared
# conformance_markers module (no hyphen, so the checkers import it by name) as modules.
TOOLS_DIR = Path(__file__).resolve().parents[1]
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))
# The repository root makes scripts.docs.snippets (standard library only) importable.
if str(TOOLS_DIR.parent) not in sys.path:
    sys.path.insert(1, str(TOOLS_DIR.parent))

PYTHON_PROJECT = TOOLS_DIR.parent / "langs" / "python" / "pyproject.toml"


def _require_pinned_markdown_it() -> None:
    """Stop the run when markdown-it-py differs from the `tools` group pin.

    The release gate parses CHANGELOG blocks with the CommonMark HTML-block tag
    list of the pinned parser. Another version gives assertion diffs that do not
    name the cause, for example when an outside `pytest` on PATH runs instead of
    the one in `langs/python/.venv`.
    """
    match = re.search(r'"markdown-it-py==([^"]+)"', PYTHON_PROJECT.read_text(encoding="utf-8"))
    if match is None:
        raise pytest.UsageError(f"{PYTHON_PROJECT} does not pin markdown-it-py")
    pinned = match.group(1)
    try:
        installed: str | None = metadata.version("markdown-it-py")
    except metadata.PackageNotFoundError:
        installed = None
    if installed != pinned:
        raise pytest.UsageError(
            f"tools/tests needs markdown-it-py {pinned} (the `tools` group pin), "
            f"but {sys.executable} has {installed or 'no markdown-it-py'}. Run "
            "`uv sync --locked --all-groups` in langs/python, then run "
            "`uv --project langs/python run python -m pytest tools/tests/`."
        )


# The script's filename uses a hyphen, so `import check_conformance_coverage` would
# normally fail. We pre-load the script under the underscore alias via importlib so
# the test module's plain `import` works. This conftest is the sole load path for
# the script-as-module in tests.
def _preload(script_filename: str, module_alias: str) -> None:
    """Pre-load a hyphenated-name script under an importable underscore alias."""
    script = TOOLS_DIR / script_filename
    if script.exists() and module_alias not in sys.modules:
        spec = importlib.util.spec_from_file_location(module_alias, script)
        assert spec is not None and spec.loader is not None
        mod = importlib.util.module_from_spec(spec)
        sys.modules[module_alias] = mod
        spec.loader.exec_module(mod)  # type: ignore[attr-defined]


def _preload_scripts() -> None:
    """Pre-load all check-*.py scripts under hyphen-stripped aliases."""
    _preload("check-conformance-coverage.py", "check_conformance_coverage")
    _preload("check-conformance-catalog.py", "check_conformance_catalog")
    _preload("check-python-interpreter.py", "check_python_interpreter")
    _preload("check-conformance-execution.py", "check_conformance_execution")
    _preload("render-conformance-matrix.py", "render_conformance_matrix")
    _preload("check-fixture-contracts.py", "check_fixture_contracts")
    _preload("check-axaml-codebehind.py", "check_axaml_codebehind")
    _preload("check-textual-views.py", "check_textual_views")
    _preload("check-layer-imports.py", "check_layer_imports")
    _preload("check-showcase-parity.py", "check_showcase_parity")
    _preload("check-version-consistency.py", "check_version_consistency")
    _preload("check-workflow-pins.py", "check_workflow_pins")
    _preload("check-fixture-sync.py", "check_fixture_sync")
    _preload("check-python-package.py", "check_python_package")
    _preload("check-release-please-state.py", "check_release_please_state")
    _preload("check-spec-adr.py", "check_spec_adr")
    _preload("release-please-labels.py", "release_please_labels")
    _preload(
        "ensure-release-changelog-unreleased.py",
        "ensure_release_changelog_unreleased",
    )
    _preload("check-typescript-schema-sync.py", "check_typescript_schema_sync")
    _preload("check-swift-package-sync.py", "check_swift_package_sync")
    _preload("check-typescript-package.py", "check_typescript_package")
    _preload("check-react-package.py", "check_react_package")
    _preload("check-vue-package.py", "check_vue_package")
    _preload("check-nuget-package.py", "check_nuget_package")
    _preload("check-dependency-locks.py", "check_dependency_locks")
    _preload("check-coverage-floor.py", "check_coverage_floor")
    _preload("compare-coverage-runs.py", "compare_coverage_runs")
    _preload("check-rust-package.py", "check_rust_package")
    _preload("smoke-swiftpm-consumer.py", "smoke_swiftpm_consumer")
    _preload("smoke-npm-consumer.py", "smoke_npm_consumer")
    _preload("create-starter.py", "create_starter")
    _preload("smoke-nuget-consumer.py", "smoke_nuget_consumer")
    _preload("smoke-rust-consumer.py", "smoke_rust_consumer")
    _preload("smoke-vue-consumer.py", "smoke_vue_consumer")
    _preload("render-csharp-release-notes.py", "render_csharp_release_notes")
    _preload("select-csharp-release.py", "select_csharp_release")
    _preload("swift-test-watchdog.py", "swift_test_watchdog")
    _preload("check-python-api.py", "check_python_api")
    _preload("check-typescript-api.py", "check_typescript_api")
    _preload("check-swift-subscript-chains.py", "check_swift_subscript_chains")
    _preload("check-swift-forwarding-overrides.py", "check_swift_forwarding_overrides")
    _preload("check-swift-debug-seams.py", "check_swift_debug_seams")
    _preload("check-rust-api-baseline.py", "check_rust_api_baseline")


def pytest_configure(config: pytest.Config) -> None:
    """Check the parser pin, then pre-load the scripts.

    The check runs in this hook, not at import time, so pytest reports a
    plain usage error instead of an ImportError traceback. It runs before
    the pre-load because check-version-consistency.py imports markdown_it.
    """
    _require_pinned_markdown_it()
    _preload_scripts()
