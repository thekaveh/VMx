"""Contract tests for Swift package and release GitHub Actions."""

import json
import re
from pathlib import Path

from .workflow_jobs import push_path_patterns, run_commands, workflow_job

REPO_ROOT = Path(__file__).resolve().parents[2]


def _workflow(name: str) -> str:
    return (REPO_ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8")


def test_swift_build_matrix_adds_the_newest_image_on_push_only() -> None:
    # #1837: pushes also build on the newest generally available macOS image with its
    # default Xcode; pull requests keep the single default-xcode cell.
    build = workflow_job(_workflow("swift.yml"), "build")
    push = re.search(r"\|\| '(\{\"include\":.*?\]\})'\) \}\}", build)
    pull_request = re.search(
        r"fromJSON\(github\.event_name == 'pull_request' && "
        r"'(\{\"include\":.*?\]\})' \|\|",
        build,
    )
    assert push is not None
    assert pull_request is not None
    push_cells = json.loads(push.group(1))["include"]
    assert {"os": "macos-26", "label": "newest-hosted-xcode", "xcode": "default"} in push_cells
    assert json.loads(pull_request.group(1))["include"] == [
        {"os": "macos-15", "label": "default-xcode", "xcode": "default"},
    ]
    # The formatting gate pins Xcode 16.0, which only the default-xcode cell runs on.
    assert "if: matrix.label == 'default-xcode'" in build


def test_swift_ci_covers_root_nested_and_manifest_parity() -> None:
    workflow = _workflow("swift.yml")

    assert '- "Package.swift"' in workflow
    assert '- "tools/check-swift-package-sync.py"' in workflow
    assert "python3 tools/check-swift-package-sync.py" in workflow
    assert "name: Build root package" in workflow
    assert "name: Test root package" in workflow
    assert "name: Build nested package" in workflow
    assert "name: Test nested package" in workflow


def test_swift_ci_uses_supported_runners_and_compiles_declared_platforms() -> None:
    workflow = _workflow("swift.yml")

    assert "macos-14" not in workflow
    assert "macos-latest" not in workflow
    assert "Xcode_15" not in workflow
    assert "/Applications/Xcode_16.0.app" in workflow
    assert 'destination: "generic/platform=iOS"' in workflow
    assert 'destination: "generic/platform=tvOS"' in workflow
    assert 'destination: "generic/platform=watchOS"' in workflow
    assert "CODE_SIGNING_ALLOWED=NO build" in workflow


def test_swift_ci_enforces_complete_strict_concurrency() -> None:
    workflow = _workflow("swift.yml")

    assert "name: Enforce strict concurrency boundaries" in workflow
    assert "if: matrix.xcode == 'default'" in workflow
    assert "-Xswiftc -strict-concurrency=complete" in workflow
    assert "-Xswiftc -warn-concurrency" in workflow
    assert "-Xswiftc -warnings-as-errors" in workflow


def test_swift_ci_enforces_strict_concurrency_for_flagship() -> None:
    workflow = _workflow("swift.yml")
    examples_job = workflow_job(workflow, "examples")
    commands = "\n".join(run_commands(examples_job))

    assert "name: Enforce NotesShowcase strict concurrency" in examples_job
    assert "-Xswiftc -strict-concurrency=complete" in commands
    assert "-Xswiftc -warn-concurrency" in commands
    assert "-Xswiftc -warnings-as-errors" in commands


def test_swift_release_requires_same_sha_semantic_tag() -> None:
    workflow = _workflow("release.yml")

    assert "refs/tags/v${tag_version}" in workflow
    assert 'git rev-parse "refs/tags/v${tag_version}^{commit}"' in workflow
    assert '"$semantic_sha" != "$GITHUB_SHA"' in workflow
    assert "does not match VMxVersion.current" in workflow


def test_swift_release_gates_both_packages_and_public_consumer() -> None:
    workflow = _workflow("release.yml")

    assert "python3 tools/check-swift-package-sync.py" in workflow
    assert "name: Build & test root package" in workflow
    assert "name: Build & test nested package" in workflow
    assert "python3 tools/smoke-swiftpm-consumer.py" in workflow
    assert "--url https://github.com/thekaveh/VMx.git" in workflow
    assert '"$tag_version"' in workflow


def test_swift_release_separates_read_only_verification_from_write_authority() -> None:
    workflow = _workflow("release.yml")
    verify = workflow_job(workflow, "swift-verify")
    release = workflow_job(workflow, "swift-release")

    assert "contents: read" in verify
    assert "contents: write" not in verify
    assert "needs: [swift-verify, release-metadata]" in release
    assert "contents: write" in release
    assert "gh release create" in "\n".join(run_commands(release))


def test_swift_release_uses_changelog_notes_after_verification() -> None:
    workflow = _workflow("release.yml")

    smoke_index = workflow.index("python3 tools/smoke-swiftpm-consumer.py")
    notes_index = workflow.index("name: Extract Swift release notes")
    release_index = workflow.index("gh release create", notes_index)

    assert smoke_index < notes_index < release_index
    assert "langs/swift/CHANGELOG.md" in workflow
    assert "--notes-file /tmp/swift-release-notes.md" in workflow


def test_swift_release_uses_the_shared_release_notes_extractor() -> None:
    workflow = _workflow("release.yml")
    swift_job = "\n".join(run_commands(workflow_job(workflow, "swift-release")))

    assert (
        'awk -v v="$tag_version" -f tools/extract-release-notes.awk langs/swift/CHANGELOG.md'
        in swift_job
    )


def test_conformance_runs_on_every_push_including_swift_release_changes() -> None:
    workflow = _workflow("conformance.yml")

    assert push_path_patterns(workflow) is None, "conformance.yml runs on every push (#1836)"


def test_swift_release_gate_tests_on_an_image_of_the_ci_build_matrix() -> None:
    # #1470: a failure on an image that CI never tested first showed up after
    # the release tags were pushed.
    verify = workflow_job(_workflow("release.yml"), "swift-verify")
    build = workflow_job(_workflow("swift.yml"), "build")
    image = re.search(r"(?m)^    runs-on: (\S+)$", verify)
    assert image is not None
    assert f'"os":"{image.group(1)}"' in build
    steps = verify.split("\n      - ")
    version = next(i for i, step in enumerate(steps) if "run: swift --version" in step)
    first_build = next(i for i, step in enumerate(steps) if "swift build" in step)
    assert version < first_build
    assert '--configuration "${{ matrix.os }} ${{ matrix.label }}"' in "\n".join(
        run_commands(build)
    )


def test_swift_ci_runs_the_library_tests_under_thread_sanitizer() -> None:
    # #1407: TSan runs on every pull request, and a report fails the job.
    workflow = _workflow("swift.yml")
    job = workflow_job(workflow, "thread-sanitizer")
    command = " ".join("\n".join(run_commands(job)).split())
    assert "runs-on: macos-15" in job
    assert "TSAN_OPTIONS: halt_on_error=1" in job
    assert (
        "python3 tools/swift-test-watchdog.py --per-test-timeout 240"
        " -- swift test --package-path langs/swift --sanitize=thread"
    ) in command
    assert "needs: [build, platforms, examples, public-api, coverage, thread-sanitizer]" in workflow


def test_swift_single_process_runs_name_and_stop_a_hung_case() -> None:
    # #1461: the coverage run is one process, so the watchdog reads XCTest's
    # output, and the test target ends a hung run by itself.
    coverage_job = workflow_job(_workflow("swift.yml"), "coverage")
    coverage = " ".join("\n".join(run_commands(coverage_job)).split())
    assert (
        "python3 tools/swift-test-watchdog.py --per-test-timeout 240"
        " -- swift test --package-path langs/swift --enable-code-coverage"
    ) in coverage
    guard = (REPO_ROOT / "langs/swift/Tests/VMxTests/TestCaseHangGuard.swift").read_text(
        encoding="utf-8"
    )
    assert "override class var defaultTestSuite: XCTestSuite" in guard
    assert "_exit(EXIT_FAILURE)" in guard
    tests = (REPO_ROOT / "langs/swift/Tests/VMxTests/CompositeVMTests.swift").read_text(
        encoding="utf-8"
    )
    # The helper's definition and the four COMP-026 deadlock guards.
    assert tests.count("waitForWorkersOrEndTheProcess(") == 1 + 4


def test_release_attaches_the_conformance_evidence_of_its_test_job() -> None:
    # #1715: the test job records its one cell; the release job attaches the files and a matrix.
    release = _workflow("release.yml")
    test_job = workflow_job(release, "swift-verify")
    release_job = workflow_job(release, "swift-release")
    test = "\n".join(run_commands(test_job))
    commands = "\n".join(run_commands(release_job))
    name = "conformance-evidence-swift-macos-15"

    assert "swift test --parallel --xunit-output conformance-results.xml" in test
    assert "check-conformance-execution.py --flavor swift" in test
    assert f"--evidence {name}.json" in test
    assert '--commit "$GITHUB_SHA"' in test
    assert (
        f"          name: {name}\n          path: {name}.json\n          if-no-files-found: error\n"
    ) in test_job
    assert (
        "          pattern: conformance-evidence-swift-*\n          merge-multiple: true\n"
        "          path: /tmp/conformance-evidence\n"
    ) in release_job
    assert (
        "render-conformance-matrix.py --flavor swift --evidence-dir /tmp/conformance-evidence"
        ' --commit "$GITHUB_SHA"'
        " --output /tmp/conformance-evidence/conformance-matrix-swift.md"
    ) in commands
    assert 'gh release create "$tag" /tmp/conformance-evidence/*' in commands
    order = ("pattern: conformance-evidence", "render-conformance-matrix.py", "gh release create")
    assert sorted(order, key=release_job.index) == list(order)
    for job in (test_job, release_job):
        assert "id-token: write" not in job
