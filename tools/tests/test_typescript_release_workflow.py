"""Contract tests for TypeScript package and release workflows."""

import json
from pathlib import Path

from .workflow_jobs import push_path_patterns, run_commands, workflow_job

REPO_ROOT = Path(__file__).resolve().parents[2]


def _workflow(name: str) -> str:
    return (REPO_ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8")


def test_typescript_example_locks_embed_current_local_vmx_metadata() -> None:
    manifest_path = REPO_ROOT / "langs/typescript/package.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    stored_fields = (
        "version",
        "license",
        "dependencies",
        "engines",
        "peerDependencies",
        "peerDependenciesMeta",
    )
    # A package with no runtime dependencies has no dependencies field (#1720), so an
    # absent field compares as absent on both sides.
    expected = {field: manifest.get(field) for field in stored_fields}
    linked_locks: list[Path] = []

    for path in sorted((REPO_ROOT / "examples/typescript").rglob("package-lock.json")):
        lock = json.loads(path.read_text(encoding="utf-8"))
        root = lock["packages"][""]
        requirements = root.get("dependencies", {}) | root.get("devDependencies", {})
        local_spec = requirements.get("@thekaveh/vmx")
        if not isinstance(local_spec, str) or not local_spec.startswith("file:"):
            continue
        package_path = local_spec.removeprefix("file:")
        if (path.parent / package_path).resolve() != manifest_path.parent:
            continue
        linked_locks.append(path)
        package = lock["packages"]["node_modules/@thekaveh/vmx"]
        assert package["resolved"] == local_spec, path.relative_to(REPO_ROOT)
        assert {field: package.get(field) for field in stored_fields} == expected, path.relative_to(
            REPO_ROOT
        )

    assert linked_locks, "no TypeScript example lock links the local VMx package"


def test_typescript_ci_triggers_for_package_verification_tools() -> None:
    workflow = _workflow("typescript.yml")

    assert '- "tools/check-typescript-package.py"' in workflow
    assert '- "tools/smoke-npm-consumer.py"' in workflow


def test_typescript_ci_verifies_floor_lts_and_current_node_lines() -> None:
    workflow = _workflow("typescript.yml")
    manifest = json.loads((REPO_ROOT / "langs/typescript/package.json").read_text(encoding="utf-8"))
    lock = json.loads(
        (REPO_ROOT / "langs/typescript/package-lock.json").read_text(encoding="utf-8")
    )

    assert manifest["engines"]["node"] == ">=20.5.0"
    assert lock["packages"][""]["engines"]["node"] == ">=20.5.0"
    assert "name: package (node${{ matrix.node-version }})" in workflow
    assert 'node-version: ["20", "22", "24", "26"]' in workflow
    assert "python3 tools/check-typescript-package.py" in workflow
    assert "python3 tools/smoke-npm-consumer.py" in workflow
    assert "--package-dir langs/typescript" in workflow
    assert 'require("./langs/typescript/package.json").version' in workflow
    assert '--version "$package_version"' in workflow
    assert "--version 3.21.0" not in workflow
    assert "name: runtime floor (node20.5.0)" in workflow
    assert 'node-version: "20.5.0"' in workflow
    assert "node scripts/check-runtime-floor.mjs" in workflow
    floor_probe = (REPO_ROOT / "langs/typescript/scripts/check-runtime-floor.mjs").read_text(
        encoding="utf-8"
    )
    assert "BatchUpdateHandle" in floor_probe
    assert "Symbol.dispose" in floor_probe
    assert "createRequire" in floor_probe
    assert 'require("../dist/index.cjs")' in floor_probe


def test_typescript_ci_runs_no_vitest_step_on_node_20() -> None:
    # #3005: vitest 5 does not support Node 20. A step that runs the tests, or reads
    # their report, is skipped on the Node 20 entry of each matrix.
    workflow = _workflow("typescript.yml")
    for name, version, count in (
        ("build", "20", 3),
        ("react", "20", 1),
        ("vue", "20", 1),
        ("example-floor", "20.19.0", 2),
    ):
        steps = [
            step
            for step in workflow_job(workflow, name).split("\n      - ")
            if "npm test" in step or "conformance-results.xml" in step
        ]
        assert len(steps) == count, name
        for step in steps:
            assert f"matrix.node-version != '{version}'" in step, step


def test_conformance_runs_on_every_push_including_typescript_release_changes() -> None:
    workflow = _workflow("conformance.yml")

    assert push_path_patterns(workflow) is None, "conformance.yml runs on every push (#1836)"


def test_production_tsconfig_emits_es2022_with_assignment_class_fields() -> None:
    test_config = json.loads(
        (REPO_ROOT / "langs/typescript/tsconfig.tests.json").read_text(encoding="utf-8")
    )
    production_config = json.loads(
        (REPO_ROOT / "langs/typescript/tsconfig.json").read_text(encoding="utf-8")
    )

    assert test_config["compilerOptions"]["lib"] == ["ES2022", "ESNext.Symbol", "DOM"]
    assert "target" not in test_config["compilerOptions"]
    assert production_config["compilerOptions"]["target"] == "ES2022"
    assert production_config["compilerOptions"]["useDefineForClassFields"] is False


_TYPESCRIPT_RELEASE_JOBS = (
    "typescript-build",
    "typescript-publish",
    "typescript-verify-published",
    "typescript-release-notes",
)


def _typescript_release_jobs() -> str:
    """The TypeScript release jobs in workflow order, each under its own key."""
    workflow = _workflow("release.yml")
    return "".join(f"{name}:\n{workflow_job(workflow, name)}" for name in _TYPESCRIPT_RELEASE_JOBS)


def test_release_uses_trusted_publishing_node_and_npm_floors_without_cache() -> None:
    jobs = _typescript_release_jobs()

    assert 'node-version: "24"' in jobs
    assert "npm install --global npm@11.18.0" in "\n".join(run_commands(jobs))
    assert "id-token: write" in jobs
    assert "environment:\n      name: npm-typescript" in jobs
    assert "cache: npm" not in jobs


def test_release_runs_every_gate_before_publish() -> None:
    release = _workflow("release.yml")
    build = workflow_job(release, "typescript-build")
    commands = run_commands(build)
    script = "\n".join(commands)
    required = [
        "npm run sync-fixtures",
        "npm run typecheck",
        "npm run typecheck:tests",
        "npm run lint",
        "npm run build",
        "npm test",
        "npm audit --package-lock-only --audit-level=low",
        "python3 tools/check-typescript-package.py",
        "python3 tools/smoke-npm-consumer.py",
    ]
    pack = "npm pack --pack-destination /tmp/npm-release"
    pack_index = script.index(pack)

    assert all(script.index(command) < pack_index for command in required)
    # The pack is the last run step of the build job, after every gate.
    assert pack in commands[-1]
    assert "--package-dir langs/typescript" in script
    # #1333: the publish job installs only the npm CLI and publishes the packed tarball.
    publish_job = workflow_job(release, "typescript-publish")
    assert "needs: [typescript-build, release-metadata]" in publish_job
    assert "name: typescript-release-${{ github.run_id }}" in publish_job
    assert '"@thekaveh/vmx@${tag_version}"' in publish_job
    for command in required:
        assert command not in publish_job


def test_release_has_mutually_exclusive_bootstrap_and_oidc_publish_steps() -> None:
    jobs = _typescript_release_jobs()
    commands = "\n".join(run_commands(jobs)) + "\n"

    assert "if: steps.npm-auth.outputs.bootstrap == 'true'" in jobs
    assert "NODE_AUTH_TOKEN: ${{ secrets.NPM_TOKEN }}" in jobs
    assert 'npm publish "$TARBALL" --access public --provenance' in commands
    assert "name: Publish with npm trusted publishing" in jobs
    assert "if: steps.npm-auth.outputs.bootstrap != 'true'" in jobs
    assert 'npm publish "$TARBALL" --access public\n' in commands


def test_release_polls_public_package_and_provenance_on_supported_node_lines() -> None:
    jobs = _typescript_release_jobs()
    commands = "\n".join(run_commands(jobs))

    assert "typescript-verify-published:" in jobs
    assert 'node-version: ["20.5.0", "22", "24", "26"]' in jobs
    assert "--poll-timeout 600" in commands
    assert "--timeout 900" in commands
    assert "--require-provenance" in commands
    helper = (REPO_ROOT / "tools/smoke-npm-consumer.py").read_text(encoding="utf-8")
    assert '"dist.attestations"' in helper
    assert "predicateType" in helper
    assert "for attempt in {1..60}" not in jobs


def test_release_notes_follow_public_verification() -> None:
    jobs = _typescript_release_jobs()

    commands = "\n".join(run_commands(jobs))
    verify_index = jobs.index("typescript-verify-published:")
    notes_index = jobs.index("typescript-release-notes:")
    create_index = jobs.index("gh release create", notes_index)

    assert "gh release create" in commands
    assert verify_index < notes_index < create_index
    assert "needs: typescript-verify-published" in jobs
    assert "langs/typescript/CHANGELOG.md" in commands
    assert "--notes-file /tmp/typescript-release-notes.md" in commands


def test_release_attaches_the_conformance_evidence_of_its_test_job() -> None:
    # #1715: the test job records its one cell; the release job attaches the files and a matrix.
    release = _workflow("release.yml")
    test_job = workflow_job(release, "typescript-build")
    release_job = workflow_job(release, "typescript-release-notes")
    test = "\n".join(run_commands(test_job))
    commands = "\n".join(run_commands(release_job))
    name = "conformance-evidence-typescript-node24"

    assert "--reporter=junit --outputFile.junit=conformance-results.xml" in test
    assert "check-conformance-execution.py --flavor typescript" in test
    assert f"--evidence {name}.json" in test
    assert '--commit "$GITHUB_SHA"' in test
    assert (
        f"          name: {name}\n          path: langs/typescript/{name}.json\n"
        "          if-no-files-found: error\n"
    ) in test_job
    assert (
        "          pattern: conformance-evidence-typescript-*\n          merge-multiple: true\n"
        "          path: /tmp/conformance-evidence\n"
    ) in release_job
    assert (
        "render-conformance-matrix.py --flavor typescript --evidence-dir /tmp/conformance-evidence"
        ' --commit "$GITHUB_SHA"'
        " --output /tmp/conformance-evidence/conformance-matrix-typescript.md"
    ) in commands
    assert 'gh release create "$tag" /tmp/conformance-evidence/*' in commands
    order = ("pattern: conformance-evidence", "render-conformance-matrix.py", "gh release create")
    assert sorted(order, key=release_job.index) == list(order)
    for job in (test_job, release_job):
        assert "id-token: write" not in job
