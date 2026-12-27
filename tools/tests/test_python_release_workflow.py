"""Contract tests for reproducible Python conformance and release jobs."""

import re
import subprocess
from pathlib import Path

from .workflow_jobs import run_commands, workflow_job

REPO_ROOT = Path(__file__).resolve().parents[2]
_PYTHON_RELEASE_JOBS = (
    "python-test",
    "python-build",
    "python-publish",
    "python-verify-published",
    "python-release-notes",
)


def _workflow(name: str) -> str:
    return (REPO_ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8")


def test_python_release_jobs_use_the_tracked_lockfile() -> None:
    workflow = _workflow("release.yml")
    python_jobs = "".join(
        f"{name}:\n{workflow_job(workflow, name)}" for name in _PYTHON_RELEASE_JOBS
    )

    assert "langs/python/uv.lock" in python_jobs
    assert "uv sync --locked --all-groups" in "\n".join(run_commands(python_jobs))
    assert "uv.lock is gitignored" not in python_jobs


def test_no_current_file_selects_python_extras() -> None:
    """The Python project has dependency groups and no extras (#1869)."""
    listed = subprocess.run(
        [
            "git",
            "ls-files",
            ".github/workflows",
            "tools",
            "CONTRIBUTING.md",
            "AGENTS.md",
            "docs/content",
            "langs/python/README.md",
        ],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=True,
        timeout=60,
    ).stdout.splitlines()
    # Built from two parts, so this file never matches its own pattern.
    extras = re.compile("--all-" + "extras|--extra[ =]")
    offenders = [
        name
        for name in listed
        if not name.startswith("tools/tests/")
        and extras.search((REPO_ROOT / name).read_text(encoding="utf-8", errors="ignore"))
    ]

    assert offenders == []


def test_python_build_backend_is_exactly_pinned() -> None:
    pyproject = (REPO_ROOT / "langs" / "python" / "pyproject.toml").read_text(encoding="utf-8")
    build_system = pyproject.split("[build-system]\n", maxsplit=1)[1].split("\n[", maxsplit=1)[0]

    assert 'requires = ["hatchling==1.31.0"]' in build_system


def test_python_release_smokes_local_wheel_before_publish() -> None:
    jobs = _jobs("release.yml")
    build_job = jobs["python-build"]
    publish_job = jobs["python-publish"]

    build_index = build_job.index("uv build --project langs/python --out-dir dist")
    install_index = build_job.index("uv pip install --python .package-venv/bin/python dist/*.whl")
    smoke_index = build_job.index(
        ".package-venv/bin/python tools/check-python-interpreter.py "
        "--expected-version 3.12 --venv .package-venv -- "
        'langs/python/scripts/smoke_test.py "$tag_version"'
    )
    upload_index = build_job.index("name: python-dist-${{ github.run_id }}")

    assert build_index < install_index < smoke_index < upload_index
    # #1333: the publish job uploads the checked files and builds nothing.
    assert "needs: [python-build, release-metadata]" in publish_job
    download_index = publish_job.index("name: python-dist-${{ github.run_id }}")
    publish_index = publish_job.index("pypa/gh-action-pypi-publish@")
    assert download_index < publish_index
    # The action name and a full commit SHA, not one literal SHA (#1363).
    assert re.search(r"pypa/gh-action-pypi-publish@[0-9a-f]{40}\b", publish_job)
    assert "      id-token: write\n" not in build_job
    assert "      id-token: write\n" in publish_job


def test_python_ci_and_release_test_the_extracted_sdist() -> None:
    ci = _workflow("python.yml")
    release = _workflow("release.yml")

    for workflow in (ci, release):
        assert "tar -xzf" in workflow
        assert 'uv sync --project "$sdist_root" --locked --all-groups' in workflow
        assert (
            'uv run --project "$sdist_root" python tools/check-python-interpreter.py '
            '--venv "$sdist_root/.venv" -- -m pytest "$sdist_root/tests/conformance" -q' in workflow
        )


def test_python_ci_and_release_verify_exact_archives_and_ci_smokes_wheel() -> None:
    ci = _workflow("python.yml")
    release = _workflow("release.yml")
    checker = "-- tools/check-python-package.py --dist dist"

    assert checker in ci
    assert checker in release
    assert "uv pip install --python .package-venv/bin/python dist/*.whl" in ci
    assert (
        ".package-venv/bin/python tools/check-python-interpreter.py "
        "--expected-version 3.12 --venv .package-venv -- "
        'langs/python/scripts/smoke_test.py "$version"' in ci
    )


def test_conformance_job_uses_the_tracked_python_lockfile() -> None:
    workflow = _workflow("conformance.yml")

    assert "uv --project langs/python sync --locked --all-groups" in workflow
    assert "uv --project langs/python run --locked --no-default-groups --group tools" in workflow


def test_python_ci_and_release_cover_314_and_audit_runtime_dependencies() -> None:
    ci = _workflow("python.yml")
    release = _workflow("release.yml")
    # The pull-request audit of every uv lock runs in security-audit.yml (#1831).
    security = _workflow("security-audit.yml")

    assert 'python-version: ["3.10", "3.11", "3.12", "3.13", "3.14"]' in ci
    assert 'python-version: ["3.10", "3.11", "3.12", "3.13", "3.14"]' in release
    assert "uv export --project . --locked --no-dev --no-emit-project --no-emit-local" in security
    assert (
        "uvx --from pip-audit==2.10.1 python "
        '"$GITHUB_WORKSPACE/tools/check-python-interpreter.py" --tool-context -- -m pip_audit'
        in security
    )
    assert (
        "uvx --from pip-audit==2.10.1 python "
        '"$GITHUB_WORKSPACE/tools/check-python-interpreter.py" --tool-context -- -m pip_audit'
        in release
    )


def test_release_metadata_is_validated_before_python_publication() -> None:
    workflow = _workflow("release.yml")
    metadata = workflow.index("release-metadata:")
    checker = workflow.index("tools/check-version-consistency.py", metadata)
    publish_job = workflow.index("python-publish:")
    publish = workflow.index("pypa/gh-action-pypi-publish@", publish_job)

    assert "needs: [python-build, release-metadata]" in workflow
    assert "uv --project langs/python sync --locked --no-default-groups --group tools" in workflow
    assert "uv --project langs/python run --locked --no-default-groups --group tools" in workflow
    assert (
        'tools/check-version-consistency.py\n          --release-tag "$GITHUB_REF_NAME"' in workflow
    )
    assert metadata < checker < publish


def _jobs(name: str) -> dict[str, str]:
    import re

    parts = re.split(r"^  ([a-z][a-z-]*):\n", _workflow(name).split("\njobs:\n")[1], flags=re.M)
    return dict(zip(parts[1::2], parts[2::2], strict=True))


def test_every_uv_setup_selects_python() -> None:
    import re

    for name in (
        "python.yml",
        "release.yml",
        "conformance.yml",
        "examples-contract-checks.yml",
        "security-audit.yml",
    ):
        for job in _jobs(name).values():
            for setup in re.findall(r"uses: astral-sh/setup-uv@.*?(?=\n      -|\Z)", job, re.S):
                assert (
                    'python-version: "3.12"' in setup
                    or 'python-version: "3.14t"' in setup  # #1867: the advisory free-threaded job
                    or 'python-version: "3.10"' in setup  # #2576: the example floor job
                    or "python-version: ${{ matrix.python-version }}" in setup
                )


def test_both_matrices_capture_identity_and_exercise_mismatch_with_cache_evidence() -> None:
    for name, key in (("python.yml", "build"), ("release.yml", "python-test")):
        job = _jobs(name)[key]
        assert "id: setup-uv" in job
        assert "steps.setup-uv.outputs.cache-hit" in job
        assert "uv python install 3.14" in job
        assert "uv python list --only-installed --managed-python" in job
        assert "uv venv --python 3.14 .venv" in job
        assert (
            ".venv/bin/python ../../tools/check-python-interpreter.py "
            "--expected-version 3.14 --venv .venv" in job
        )
        assert "--capture-output" in job
        for module in (
            "ruff check src tests",
            "ruff format --check src tests",
            "mypy --strict src/vmx",
            "mypy --config-file mypy-tests.ini tests",
            "pytest",
        ):
            assert f"--venv .venv -- -m {module}" in job
    assert '"tools/check-python-interpreter.py"' in _workflow("python.yml")


def test_release_dispatch_runs_only_python_validation_even_on_tag_refs() -> None:
    import re

    workflow = _workflow("release.yml")
    assert "  workflow_dispatch:" in workflow
    assert "group: release-${{ github.event_name }}-${{ github.ref }}" in workflow
    for name, job in _jobs("release.yml").items():
        condition = re.search(r"^    if: (.+)$", job, re.M)
        assert condition is not None, name
        expression = condition.group(1)
        # Evaluate the deliberately small event/ref expression grammar used by this workflow.
        for ref in (
            "refs/heads/develop",
            "refs/tags/python-v1.0.0",
            "refs/tags/csharp-v1.0.0",
            "refs/tags/react-v1.0.0",
            "refs/tags/vue-v1.0.0",
            "refs/tags/swift-v1.0.0",
            "refs/tags/rust-v1.0.0",
            "refs/tags/typescript-v1.0.0",
        ):
            expr = expression.replace("github.event_name", repr("workflow_dispatch")).replace(
                "github.ref", repr(ref)
            )
            expr = expr.replace("&&", " and ").replace("||", " or ")
            allowed = eval(expr, {"__builtins__": {}, "startsWith": str.startswith})
            assert bool(allowed) == (name == "python-test"), (name, ref)
        if name != "python-test":
            assert expression.startswith("github.event_name == 'push'"), name
    test_job = _jobs("release.yml")["python-test"]
    assert "name: Verify tag commit is on main\n        if: github.event_name == 'push'" in test_job
    assert 'git merge-base --is-ancestor "$GITHUB_SHA" origin/main' in test_job


def test_release_push_still_selects_only_the_matching_flavor() -> None:
    import re

    refs = [
        f"refs/tags/{flavor}-v1.0.0"
        for flavor in (
            "python",
            "csharp",
            "csharp-notifications",
            "csharp-dependency-injection",
            "typescript",
            "react",
            "vue",
            "rust",
            "swift",
        )
    ]
    for name, job in _jobs("release.yml").items():
        condition = re.search(r"^    if: (.+)$", job, re.M)
        assert condition is not None
        for ref in refs:
            expression = condition.group(1).replace("github.event_name", repr("push"))
            expression = expression.replace("github.ref", repr(ref))
            expression = expression.replace("&&", " and ").replace("||", " or ")
            allowed = eval(expression, {"__builtins__": {}, "startsWith": str.startswith})
            family = name.split("-")[0]
            expected = name == "release-metadata" or ref.startswith(f"refs/tags/{family}-")
            assert bool(allowed) == expected, (name, ref)


def test_matrix_shapes_and_quality_gates_remain_intact() -> None:
    ci = _jobs("python.yml")["build"]
    release = _jobs("release.yml")["python-test"]
    # The push matrix is the full list; pull requests run only ubuntu-latest (#economize).
    assert '["ubuntu-latest","macos-latest","windows-latest"]' in ci
    assert "runs-on: ubuntu-latest" in release
    for job in (ci, release):
        assert "python-version: ${{ matrix.python-version }}" in job
        assert "uv sync --locked --all-groups" in job
        assert 'version: "0.11.28"' in job
        assert "continue-on-error" not in job
    assert "-m pytest --cov=vmx --cov-report=xml -v" in ci
    assert "files: langs/python/coverage.xml" in ci


def test_guards_rely_on_the_captured_executable_instead_of_repeating_it() -> None:
    # #783: the identity step records the executable in GITHUB_ENV, and later
    # --venv guards read it, so no guard repeats --expected-executable.
    for name in ("python.yml", "release.yml", "conformance.yml"):
        assert "--expected-executable" not in _workflow(name), name


def test_python_run_commands_assert_one_explicit_environment_context() -> None:
    for name in ("python.yml", "release.yml", "conformance.yml"):
        for line in _workflow(name).splitlines():
            if "uv " in line and " run " in line and " python " in line:
                assert line.count("check-python-interpreter.py") == 1, line
                assert "--venv " in line or "--tool-context" in line, line


def test_release_attaches_the_conformance_evidence_of_its_test_job() -> None:
    # #1715: the test job records each matrix cell; the release job attaches the files and a matrix.
    release = _workflow("release.yml")
    test_job = workflow_job(release, "python-test")
    release_job = workflow_job(release, "python-release-notes")
    test = "\n".join(run_commands(test_job))
    commands = "\n".join(run_commands(release_job))
    name = "conformance-evidence-python-py${{ matrix.python-version }}"

    assert "-m pytest --junitxml=conformance-results.xml -o junit_family=xunit1" in test
    assert "check-conformance-execution.py --flavor python" in test
    assert f'--evidence "{name}.json"' in test
    assert '--commit "$GITHUB_SHA"' in test
    assert (
        f"          name: {name}\n          path: langs/python/{name}.json\n"
        "          if-no-files-found: error\n"
    ) in test_job
    assert (
        "          pattern: conformance-evidence-python-*\n          merge-multiple: true\n"
        "          path: /tmp/conformance-evidence\n"
    ) in release_job
    assert (
        "render-conformance-matrix.py --flavor python --evidence-dir /tmp/conformance-evidence"
        ' --commit "$GITHUB_SHA"'
        " --output /tmp/conformance-evidence/conformance-matrix-python.md"
    ) in commands
    assert 'gh release create "$tag" /tmp/conformance-evidence/*' in commands
    order = ("pattern: conformance-evidence", "render-conformance-matrix.py", "gh release create")
    assert sorted(order, key=release_job.index) == list(order)
    for job in (test_job, release_job):
        assert "id-token: write" not in job
