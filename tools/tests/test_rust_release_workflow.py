"""Contract tests for Rust package and crates.io release workflows."""

import re
from pathlib import Path

from .workflow_jobs import push_path_patterns, run_commands, workflow_job

REPO_ROOT = Path(__file__).resolve().parents[2]


def _workflow(name: str) -> str:
    return (REPO_ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8")


def test_rust_ci_triggers_for_package_verification_tools() -> None:
    workflow = _workflow("rust.yml")

    assert '- "tools/check-rust-package.py"' in workflow
    assert '- "tools/check-rust-doc-snippets.py"' in workflow
    assert '- "tools/smoke-rust-consumer.py"' in workflow
    assert '- "docs/content/getting-started/rust.md"' in workflow


def test_rust_ci_verifies_packaged_consumers_on_msrv_and_stable() -> None:
    workflow = _workflow("rust.yml")

    assert "name: package (${{ matrix.toolchain }})" in workflow
    assert 'toolchain: ["1.88.0", "stable"]' in workflow
    assert "cargo package --locked --manifest-path langs/rust/Cargo.toml" in workflow
    assert "cargo test --locked --manifest-path langs/rust/Cargo.toml" in workflow
    assert "python3 tools/check-rust-package.py" in workflow
    assert "python3 tools/check-rust-doc-snippets.py" in workflow
    assert "python3 tools/smoke-rust-consumer.py" in workflow
    assert "--package-dir langs/rust" in workflow


def test_rust_ci_keeps_example_lockfiles_immutable() -> None:
    workflow = _workflow("rust.yml")

    assert (
        "cargo run --locked --manifest-path examples/rust/console/hello-vmx/Cargo.toml" in workflow
    )
    assert (
        "cargo test --locked --manifest-path examples/rust/tui/notes-showcase/Cargo.toml"
        in workflow
    )
    assert (
        "cargo run --locked --manifest-path examples/rust/tui/notes-showcase/Cargo.toml -- --smoke"
        in workflow
    )


def test_rust_ci_denies_advisories_in_every_committed_lockfile() -> None:
    # The pull-request audit of every Cargo lock runs in security-audit.yml (#1831).
    workflow = _workflow("security-audit.yml")

    assert "cargo install cargo-audit --version 0.22.2 --locked" in workflow
    for relative in (
        "langs/rust/Cargo.lock",
        "examples/rust/console/hello-vmx/Cargo.lock",
        "examples/rust/tui/notes-showcase/Cargo.lock",
        "benchmarks/rust/Cargo.lock",
    ):
        assert f"cargo audit --file {relative} --deny warnings" in workflow


def test_rust_application_example_lockfiles_are_committed_by_policy() -> None:
    gitignore = (REPO_ROOT / ".gitignore").read_text(encoding="utf-8")

    for relative in (
        "examples/rust/console/hello-vmx/Cargo.lock",
        "examples/rust/tui/notes-showcase/Cargo.lock",
    ):
        assert (REPO_ROOT / relative).is_file()
        assert f"!/{relative}" in gitignore


def test_rust_library_lockfile_is_committed_and_ci_uses_it() -> None:
    gitignore = (REPO_ROOT / ".gitignore").read_text(encoding="utf-8")
    workflow = _workflow("rust.yml")

    assert (REPO_ROOT / "langs/rust/Cargo.lock").is_file()
    assert "!/langs/rust/Cargo.lock" in gitignore
    assert "cargo clippy --locked --manifest-path langs/rust/Cargo.toml" in workflow


def test_rust_examples_do_not_claim_a_lower_msrv_than_vmx() -> None:
    def read_msrv(path: Path) -> tuple[int, ...] | None:
        match = re.search(
            r'^rust-version = "([0-9.]+)"$',
            path.read_text(encoding="utf-8"),
            re.MULTILINE,
        )
        return tuple(int(part) for part in match.group(1).split(".")) if match else None

    library_msrv = read_msrv(REPO_ROOT / "langs/rust/Cargo.toml")
    assert library_msrv is not None

    for manifest_path in (
        REPO_ROOT / "examples/rust/console/hello-vmx/Cargo.toml",
        REPO_ROOT / "examples/rust/tui/notes-showcase/Cargo.toml",
    ):
        example_msrv = read_msrv(manifest_path)
        assert example_msrv is not None, f"{manifest_path} must declare rust-version"
        assert example_msrv >= library_msrv


def test_rust_test_only_json_dependency_is_not_published_at_runtime() -> None:
    manifest = (REPO_ROOT / "langs/rust/Cargo.toml").read_text(encoding="utf-8")
    runtime, development = manifest.split("[dev-dependencies]", maxsplit=1)

    assert "serde_json" not in runtime
    assert 'serde_json = "1.0.145"' in development


def test_rust_reactive_facade_has_no_unused_backend_dependency_or_claim() -> None:
    manifest = (REPO_ROOT / "langs/rust/Cargo.toml").read_text(encoding="utf-8")
    assert "rxrust" not in manifest

    for relative in (
        "AGENTS.md",
        "README.md",
        "langs/rust/README.md",
        "docs/content/installation.md",
        "docs/content/flavors/index.md",
        "docs/content/flavors/rust.md",
    ):
        content = (REPO_ROOT / relative).read_text(encoding="utf-8")
        assert "rxrust" not in content, f"stale backend claim in {relative}"


def test_rust_release_recovery_preserves_immutable_tags() -> None:
    runbook = (REPO_ROOT / "langs/rust/RELEASING.md").read_text(encoding="utf-8")

    assert "remove the unused failed tag" not in runbook
    assert "new patch version and tag" in runbook


def test_contributing_rust_commands_match_release_baseline() -> None:
    guide = (REPO_ROOT / "CONTRIBUTING.md").read_text(encoding="utf-8")
    rust = guide.split("### 2.5 Rust", maxsplit=1)[1].split("### 2.6 Cross-cutting", maxsplit=1)[0]

    assert "cargo fmt --check" in rust
    assert "cargo clippy --locked --all-targets --all-features -- -D warnings" in rust
    assert "cargo test --locked --all-features" in rust
    assert 'RUSTDOCFLAGS="-D warnings" cargo doc --locked --all-features --no-deps' in rust
    assert "cargo package --locked" in rust
    assert "--allow-dirty" not in rust


def test_local_rust_gates_run_the_package_check_after_packaging() -> None:
    # AGENTS.md links CONTRIBUTING.md §2 for the commands instead of copying them.
    sections = {"CONTRIBUTING.md": ("### 2.5 Rust", "### 2.6 Cross-cutting")}
    for name, (start, end) in sections.items():
        text = (REPO_ROOT / name).read_text(encoding="utf-8")
        block = text.split(start, maxsplit=1)[1].split(end, maxsplit=1)[0]
        assert "cd langs/rust" in block, name
        package = block.index("cargo package --locked")
        check = block.index("python3 ../../tools/check-rust-package.py")
        assert package < check, name
        assert (REPO_ROOT / "langs/rust/../../tools/check-rust-package.py").is_file()


def test_branch_rust_ci_runs_every_gate_on_the_msrv() -> None:
    workflow = _workflow("rust.yml")
    job = workflow_job(workflow, "msrv")
    # Each command ends with a newline, so a match must end at a line end.
    commands = "".join(f"{command}\n" for command in run_commands(job))
    manifest = "--manifest-path langs/rust/Cargo.toml"

    assert "toolchain: 1.88.0" in job
    assert "components: rustfmt, clippy" in job
    for command in (
        f"cargo fmt {manifest} -- --check",
        f"cargo clippy --locked {manifest} --all-features --all-targets -- -D warnings",
        f"cargo clippy --locked {manifest} --all-targets -- -D warnings",
        f"cargo test --locked {manifest} --all-features\n",
        f"cargo test --locked {manifest}\n",
        f"cargo doc --locked {manifest} --all-features --no-deps",
    ):
        assert command in commands, command
    assert "RUSTDOCFLAGS: -D warnings" in job
    assert "needs: [build, msrv, examples, package, public-api, coverage]" in workflow


def test_branch_rust_ci_treats_rustdoc_warnings_as_errors() -> None:
    workflow = _workflow("rust.yml")

    assert "RUSTDOCFLAGS: -D warnings" in workflow
    assert (
        "cargo doc --locked --manifest-path langs/rust/Cargo.toml --all-features --no-deps"
    ) in workflow


def test_conformance_runs_on_every_push_including_rust_release_changes() -> None:
    workflow = _workflow("conformance.yml")

    assert push_path_patterns(workflow) is None, "conformance.yml runs on every push (#1836)"


_RUST_RELEASE_JOBS = (
    "rust-test",
    "rust-conformance",
    "rust-audit",
    "rust-publish",
    "rust-verify-published",
    "rust-release-notes",
)


def _rust_release_jobs() -> str:
    """The Rust release jobs in workflow order, each under its own key."""
    workflow = _workflow("release.yml")
    return "".join(f"{name}:\n{workflow_job(workflow, name)}" for name in _RUST_RELEASE_JOBS)


def test_release_runs_msrv_stable_and_five_flavor_gates_before_publish() -> None:
    jobs = _rust_release_jobs()
    commands = "\n".join(run_commands(jobs))

    assert 'toolchain: ["1.88.0", "stable"]' in jobs
    for command in (
        "cargo fmt --manifest-path langs/rust/Cargo.toml -- --check",
        "cargo clippy --locked --manifest-path langs/rust/Cargo.toml "
        "--all-targets --all-features -- -D warnings",
        "cargo test --locked --manifest-path langs/rust/Cargo.toml --all-features",
        "cargo doc --locked --manifest-path langs/rust/Cargo.toml --all-features --no-deps",
        "python3 tools/check-rust-package.py",
        "python3 tools/smoke-rust-consumer.py",
        "tools/check-conformance-coverage.py --require csharp --require python "
        "--require typescript --require swift --require rust",
    ):
        assert command in commands
    assert "cargo install cargo-audit --version 0.22.2 --locked" in commands
    assert "cargo audit --file langs/rust/Cargo.lock --deny warnings" in commands
    assert "needs: [rust-test, rust-conformance, rust-audit, release-metadata]" in jobs


def test_release_rejects_non_main_or_mismatched_tag_before_authentication() -> None:
    jobs = _rust_release_jobs()
    commands = "\n".join(run_commands(jobs))
    ancestry_command = 'git merge-base --is-ancestor "$GITHUB_SHA" origin/main'
    version_command = 'tag_version="${GITHUB_REF#refs/tags/rust-v}"'
    assert ancestry_command in commands
    assert version_command in commands

    ancestry = jobs.index(ancestry_command)
    version = jobs.index(version_command)
    auth = jobs.index("name: Authenticate with crates.io trusted publishing")

    assert ancestry < auth
    assert version < auth
    assert "startsWith(github.ref, 'refs/tags/rust-v')" in jobs


def test_release_has_protected_mutually_exclusive_bootstrap_and_oidc_paths() -> None:
    jobs = _rust_release_jobs()

    assert "environment:\n      name: crates-rust" in jobs
    assert "id-token: write" in jobs
    assert "CRATES_IO_TOKEN: ${{ secrets.CRATES_IO_TOKEN }}" in jobs
    assert "if: steps.crates-auth-mode.outputs.bootstrap == 'true'" in jobs
    assert "CARGO_REGISTRY_TOKEN: ${{ secrets.CRATES_IO_TOKEN }}" in jobs
    assert "if: steps.crates-auth-mode.outputs.bootstrap != 'true'" in jobs
    assert "rust-lang/crates-io-auth-action@" in jobs
    assert "CARGO_REGISTRY_TOKEN: ${{ steps.auth.outputs.token }}" in jobs
    publish = "cargo publish --locked --manifest-path langs/rust/Cargo.toml"
    assert "\n".join(run_commands(jobs)).count(publish) == 2
    assert "--allow-dirty" not in jobs


def test_release_polls_registry_docs_and_public_consumers_before_notes() -> None:
    jobs = _rust_release_jobs()

    commands = "\n".join(run_commands(jobs))
    verify = jobs.index("rust-verify-published:")
    notes = jobs.index("rust-release-notes:")
    create = jobs.index("gh release create", notes)

    assert "gh release create" in commands
    assert 'toolchain: ["1.88.0", "stable"]' in jobs
    assert "--poll-timeout 1800" in commands
    assert "--timeout 2100" in commands
    assert "timeout-minutes: 45" in jobs
    assert "needs: rust-publish" in jobs
    assert "needs: rust-verify-published" in jobs
    assert "langs/rust/CHANGELOG.md" in commands
    assert verify < notes < create


def test_release_attaches_the_conformance_evidence_of_its_test_job() -> None:
    # #1715: the test job records each matrix cell; the release job attaches the files and a matrix.
    release = _workflow("release.yml")
    test_job = workflow_job(release, "rust-test")
    release_job = workflow_job(release, "rust-release-notes")
    test = "\n".join(run_commands(test_job))
    commands = "\n".join(run_commands(release_job))
    name = "conformance-evidence-rust-${{ matrix.toolchain }}"

    assert "--all-features 2>&1 | tee cargo-test.log" in test
    assert "check-conformance-execution.py --flavor rust" in test
    assert f'--evidence "{name}.json"' in test
    assert '--commit "$GITHUB_SHA"' in test
    assert (
        f"          name: {name}\n          path: {name}.json\n          if-no-files-found: error\n"
    ) in test_job
    assert (
        "          pattern: conformance-evidence-rust-*\n          merge-multiple: true\n"
        "          path: /tmp/conformance-evidence\n"
    ) in release_job
    assert (
        "render-conformance-matrix.py --flavor rust --evidence-dir /tmp/conformance-evidence"
        ' --commit "$GITHUB_SHA"'
        " --output /tmp/conformance-evidence/conformance-matrix-rust.md"
    ) in commands
    assert 'gh release create "$tag" /tmp/conformance-evidence/*' in commands
    order = ("pattern: conformance-evidence", "render-conformance-matrix.py", "gh release create")
    assert sorted(order, key=release_job.index) == list(order)
    for job in (test_job, release_job):
        assert "id-token: write" not in job
