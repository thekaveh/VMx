"""Unit tests for tools/check-swift-forwarding-overrides.py (#1933)."""

from __future__ import annotations

import re
from pathlib import Path

import check_swift_forwarding_overrides as csfo
import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SOURCES = "langs/swift/Sources/VMx"

# Base members the fixture adds to ComponentVMBase after the probe it always has.
MIXED_BASE_MEMBERS = """    private func hidden() {}
    static func make() {}
    final func sealed() {}
    open private(set) var counted: Int = 0
    // open func commented() {}
    let text = "{ open func inString() }"
    let label = "\\("}")"
    open func real() {}
"""

OVERRIDE_PROBE = "    open override func probe() {}\n"


def _write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def _fixture(
    root: Path,
    *,
    base_members: str = "",
    component: str = "",
    composite: str = "",
) -> None:
    """Write the five forwarding and base classes, with the given members and overrides."""
    sources = root / SOURCES
    _write(
        sources / "Components/ComponentVMBase.swift",
        "open class ComponentVMBase {\n    open func probe() {}\n" + base_members + "}\n",
    )
    _write(
        sources / "Components/ComponentVMOf.swift",
        "open class ComponentVMOf<Model>: ComponentVMBase {\n}\n",
    )
    _write(
        sources / "Composites/CompositeVM.swift",
        "open class CompositeVM<Child: ComponentVMBase>:\n    ComponentVMBase {\n}\n",
    )
    _write(
        sources / "Forwarding/ForwardingComponentVM.swift",
        "open class ForwardingComponentVM<Model>: ComponentVMOf<Model> {\n" + component + "}\n",
    )
    _write(
        sources / "Forwarding/ForwardingCompositeVM.swift",
        "open class ForwardingCompositeVM<Child: ComponentVMBase>: CompositeVM<Child> {\n"
        + composite
        + "}\n",
    )


@pytest.fixture
def no_allowlist(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(csfo, "ALLOWLIST", {})


def test_reports_a_base_member_no_decorator_overrides(tmp_path, no_allowlist, capsys) -> None:
    _fixture(tmp_path)

    assert csfo.main(["--root", str(tmp_path)]) == 1
    captured = capsys.readouterr()
    assert "ForwardingComponentVM inherits ComponentVMBase member 'probe'" in captured.out
    assert "ForwardingCompositeVM inherits ComponentVMBase member 'probe'" in captured.out
    assert "FAIL" in captured.err


def test_an_override_in_each_decorator_passes(tmp_path, no_allowlist, capsys) -> None:
    _fixture(tmp_path, component=OVERRIDE_PROBE, composite=OVERRIDE_PROBE)

    assert csfo.main(["--root", str(tmp_path)]) == 0
    assert "OK" in capsys.readouterr().out


def test_an_allowlist_entry_passes_for_its_decorator(tmp_path, monkeypatch) -> None:
    reason = "reviewed in the test"
    monkeypatch.setattr(
        csfo,
        "ALLOWLIST",
        {"ForwardingComponentVM": {"probe": reason}, "ForwardingCompositeVM": {"probe": reason}},
    )
    _fixture(tmp_path)

    assert csfo.main(["--root", str(tmp_path)]) == 0


def test_reports_an_allowlist_entry_that_names_no_member(tmp_path, monkeypatch, capsys) -> None:
    monkeypatch.setattr(csfo, "ALLOWLIST", {"ForwardingComponentVM": {"gone": "reason"}})
    _fixture(tmp_path, component=OVERRIDE_PROBE, composite=OVERRIDE_PROBE)

    assert csfo.main(["--root", str(tmp_path)]) == 1
    assert "ALLOWLIST entry 'gone' for ForwardingComponentVM" in capsys.readouterr().out


def test_lists_only_members_a_subclass_can_override(tmp_path, no_allowlist) -> None:
    _fixture(tmp_path, base_members=MIXED_BASE_MEMBERS)

    for decorator in ("ForwardingComponentVM", "ForwardingCompositeVM"):
        names = {
            re.search(r"member '(\w+)'", line).group(1)  # type: ignore[union-attr]
            for line in csfo.findings(tmp_path)
            if f"{decorator} inherits" in line
        }
        assert names == {"probe", "counted", "real"}


def test_reports_a_missing_class_declaration(tmp_path, no_allowlist, capsys) -> None:
    _fixture(tmp_path, component=OVERRIDE_PROBE, composite=OVERRIDE_PROBE)
    (tmp_path / SOURCES / "Components/ComponentVMOf.swift").unlink()

    assert csfo.main(["--root", str(tmp_path)]) == 1
    assert "no `open class ComponentVMOf` declaration found" in capsys.readouterr().out


def test_the_repository_has_no_unlisted_inherited_member() -> None:
    assert csfo.findings(REPO_ROOT) == []


def test_the_swift_workflow_runs_the_check() -> None:
    workflow = (REPO_ROOT / ".github/workflows/swift.yml").read_text(encoding="utf-8")
    assert "run: python3 tools/check-swift-forwarding-overrides.py\n" in workflow
    assert '- "tools/check-swift-forwarding-overrides.py"' in workflow
