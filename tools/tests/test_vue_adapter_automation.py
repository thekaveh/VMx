"""Contracts for the official Vue adapter's CI wiring (#394, ADR-0428)."""

import json
import re
from pathlib import Path

from .workflow_jobs import run_commands, workflow_job

ROOT = Path(__file__).resolve().parents[2]
TYPESCRIPT = (ROOT / ".github/workflows/typescript.yml").read_text(encoding="utf-8")


def test_typescript_ci_checks_the_adapter_on_every_node_line() -> None:
    vue = workflow_job(TYPESCRIPT, "vue")
    commands = "\n".join(run_commands(vue)) + "\n"
    assert "name: vue adapter (node${{ matrix.node-version }})" in vue
    assert 'node-version: ["20", "22", "24", "26"]' in vue
    assert "npm install" not in vue
    for command in (
        "npm ci --prefix packages/vue\n",
        "npm run check:deps --prefix packages/vue\n",
        "npm run typecheck --prefix packages/vue\n",
        "npm run lint --prefix packages/vue\n",
        "npm run build --prefix packages/vue\n",
        "npm test --prefix packages/vue\n",
        "python3 tools/check-vue-package.py\n",
    ):
        assert command in commands, command
    needs = re.search(r"needs: \[(.*)\]", workflow_job(TYPESCRIPT, "required"))
    assert needs is not None and "vue" in needs.group(1).split(", ")


def test_api_baseline_is_tracked_and_checked_after_the_build() -> None:
    baseline = (ROOT / "packages/vue/api/vmx-vue.api.txt").read_text(encoding="utf-8")
    assert baseline.startswith("// Public declarations of @thekaveh/vmx-vue:")
    vue = workflow_job(TYPESCRIPT, "vue")
    commands = "\n".join(run_commands(vue)) + "\n"
    check = commands.index(
        "python3 ../../tools/check-typescript-api.py --dist dist --package-json package.json"
        " --baseline api/vmx-vue.api.txt\n"
    )
    assert commands.index("npm run build --prefix packages/vue\n") < check


def test_automation_owns_and_audits_the_adapter() -> None:
    assert "packages/vue/**     @thekaveh\n" in (ROOT / ".github/CODEOWNERS").read_text()
    security = (ROOT / ".github/workflows/security-audit.yml").read_text(encoding="utf-8")
    assert "          - packages/vue\n" in workflow_job(security, "npm")


def test_the_adapter_has_its_three_peers_and_no_runtime_dependency() -> None:
    # ADR-0428 rule 1.
    manifest = json.loads((ROOT / "packages/vue/package.json").read_text(encoding="utf-8"))
    assert manifest["peerDependencies"] == {
        "@thekaveh/vmx": "^3.30.0",
        "rxjs": "^7.8.0",
        "vue": "^3.5.0",
    }
    assert "dependencies" not in manifest
    assert manifest["engines"]["node"] == ">=20.5.0"


def test_the_compatibility_matrix_names_the_peer_ranges() -> None:
    manifest = json.loads((ROOT / "packages/vue/package.json").read_text(encoding="utf-8"))
    matrix = (ROOT / "compatibility-matrix.md").read_text(encoding="utf-8")
    section = matrix.split("## 5. Vue adapter compatibility\n", 1)[1]
    peers = manifest["peerDependencies"]
    ranges = " | ".join(peers[name] for name in ("@thekaveh/vmx", "vue", "rxjs"))
    assert f"| {manifest['version']} | {ranges} | " in section
