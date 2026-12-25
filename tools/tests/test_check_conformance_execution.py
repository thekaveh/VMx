"""Unit tests for tools/check-conformance-execution.py (#345)."""

from __future__ import annotations

import json
import textwrap
from pathlib import Path

import check_conformance_execution as cce
import conformance_markers as cm
import pytest

CATALOG = """\
# Conformance

### LIFE-001
### LIFE-002
### LIFE-003
### LIFE-004
### THEME-001
"""


CSHARP_PROJECT = "langs/csharp/tests/VMx.Conformance.Tests/VMx.Conformance.Tests.csproj"
CSHARP_CASES = "langs/csharp/tests/VMx.Conformance.Tests/LifecycleTests.cs"


def _repo(tmp_path: Path) -> Path:
    (tmp_path / "spec").mkdir()
    (tmp_path / "spec/12-conformance.md").write_text(CATALOG, encoding="utf-8")
    return tmp_path


def _csharp_repo(tmp_path: Path, frameworks: str = "net8.0") -> Path:
    repo = _repo(tmp_path)
    _write(
        repo / CSHARP_PROJECT,
        "<Project><PropertyGroup>"
        f"<TargetFrameworks>{frameworks}</TargetFrameworks>"
        "</PropertyGroup></Project>",
    )
    return repo


def _write(path: Path, text: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(textwrap.dedent(text), encoding="utf-8")
    return path


def _pytest_case(name: str, ident: str, body: str = "", classname: str = "tests.t") -> str:
    return (
        f'<testcase classname="{classname}" name="{name}">'
        f'<properties><property name="conformance" value="{ident}"/></properties>'
        f"{body}</testcase>"
    )


def _pytest_report(tmp_path: Path, *cases: str, declared: int | None = None) -> Path:
    count = len(cases) if declared is None else declared
    return _write(
        tmp_path / "junit.xml",
        f'<testsuites><testsuite name="pytest" tests="{count}">{"".join(cases)}'
        "</testsuite></testsuites>",
    )


def _run(tmp_path: Path, flavor: str, *reports: Path) -> tuple[int, dict]:
    evidence = tmp_path / "evidence.json"
    rc = cce.check(
        flavor,
        list(reports),
        repo_root=tmp_path,
        evidence_path=evidence,
        commit="abc123",
        toolchain="tool 1.0",
        configuration="unit",
    )
    data = json.loads(evidence.read_text(encoding="utf-8")) if evidence.exists() else {}
    return rc, data


# ─── Classification and aggregation ──────────────────────────────────────────


def test_every_status_is_classified_and_the_gate_fails(tmp_path: Path, capsys) -> None:
    repo = _repo(tmp_path)
    report = _pytest_report(
        tmp_path,
        _pytest_case("test_passed", "LIFE-001"),
        _pytest_case("test_failed", "LIFE-002", '<failure message="boom"/>'),
        _pytest_case("test_skipped", "LIFE-003", '<skipped message="later"/>'),
    )

    rc, data = _run(repo, "python", report)

    assert rc == 1
    statuses = {ident: item["status"] for ident, item in data["ids"].items()}
    assert statuses == {
        "LIFE-001": "passed",
        "LIFE-002": "failed",
        "LIFE-003": "skipped",
        "LIFE-004": "missing",
    }
    assert "THEME-001" not in data["ids"]  # scenario IDs stay with the examples
    err = capsys.readouterr().err
    assert "LIFE-002: failed (test_failed [failed])" in err
    assert "LIFE-003: skipped (test_skipped [skipped])" in err
    assert "LIFE-004: missing" in err


def test_provenance_fields_are_recorded(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    report = _pytest_report(tmp_path, *(_pytest_case(f"t{n}", f"LIFE-00{n}") for n in range(1, 5)))

    rc, data = _run(repo, "python", report)

    assert rc == 0
    assert (data["commit"], data["toolchain"], data["configuration"]) == (
        "abc123",
        "tool 1.0",
        "unit",
    )
    assert data["counts"] == {"passed": 4, "failed": 0, "skipped": 0, "missing": 0}
    assert data["rule"].startswith("an ID passes when no executed case")


def test_parameterized_cases_pass_only_when_no_variant_fails(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    others = [_pytest_case(f"t{n}", f"LIFE-00{n}") for n in (3, 4)]
    report = _pytest_report(
        tmp_path,
        _pytest_case("test_param[a]", "LIFE-001"),
        _pytest_case("test_param[b]", "LIFE-001", '<skipped message="n/a"/>'),
        _pytest_case("test_other[a]", "LIFE-002"),
        _pytest_case("test_other[b]", "LIFE-002", '<failure message="variant b"/>'),
        *others,
    )

    rc, data = _run(repo, "python", report)

    assert rc == 1
    assert data["ids"]["LIFE-001"]["status"] == "passed"  # a skipped variant is ignored
    assert data["ids"]["LIFE-002"]["status"] == "failed"
    assert len(data["ids"]["LIFE-002"]["cases"]) == 2


def test_duplicated_reports_of_one_case_all_count(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    base = [_pytest_case(f"t{n}", f"LIFE-00{n}") for n in range(1, 5)]
    first = _pytest_report(tmp_path, *base)
    second = _write(
        tmp_path / "rerun.xml",
        '<testsuite name="rerun" tests="1">'
        + _pytest_case("t1", "LIFE-001", '<failure message="flaky"/>')
        + "</testsuite>",
    )

    rc, data = _run(repo, "python", first, second)

    assert rc == 1
    assert [case["outcome"] for case in data["ids"]["LIFE-001"]["cases"]] == ["passed", "failed"]


def test_all_skipped_variants_do_not_qualify(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    report = _pytest_report(
        tmp_path,
        _pytest_case("test_a[x]", "LIFE-001", "<skipped/>"),
        _pytest_case("test_a[y]", "LIFE-001", "<skipped/>"),
        *(_pytest_case(f"t{n}", f"LIFE-00{n}") for n in (2, 3, 4)),
    )

    rc, data = _run(repo, "python", report)

    assert rc == 1
    assert data["ids"]["LIFE-001"]["status"] == "skipped"


# ─── Untrustworthy reports ───────────────────────────────────────────────────


def test_truncated_report_is_rejected(tmp_path: Path, capsys) -> None:
    repo = _repo(tmp_path)
    report = _write(
        tmp_path / "junit.xml",
        '<testsuites><testsuite name="pytest" tests="4">' + _pytest_case("t1", "LIFE-001"),
    )

    rc, data = _run(repo, "python", report)

    assert rc == 2
    assert data == {}
    assert "unreadable or truncated" in capsys.readouterr().err


def test_report_that_disagrees_with_its_totals_is_rejected(tmp_path: Path, capsys) -> None:
    repo = _repo(tmp_path)
    report = _pytest_report(tmp_path, _pytest_case("t1", "LIFE-001"), declared=4)

    assert _run(repo, "python", report)[0] == 2
    assert "declares 4 tests but lists 1" in capsys.readouterr().err


def test_pytest_collection_failure_is_rejected(tmp_path: Path, capsys) -> None:
    repo = _repo(tmp_path)
    report = _pytest_report(
        tmp_path,
        *(_pytest_case(f"t{n}", f"LIFE-00{n}") for n in range(1, 5)),
        '<testcase classname="" name="tests.conformance.test_broken">'
        '<error message="collection failure">ImportError</error></testcase>',
    )

    assert _run(repo, "python", report)[0] == 2
    assert "collection failure" in capsys.readouterr().err


def test_empty_report_is_rejected(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    report = _write(tmp_path / "junit.xml", '<testsuite name="pytest" tests="0"></testsuite>')

    assert _run(repo, "python", report)[0] == 2


def test_missing_report_file_is_rejected(tmp_path: Path) -> None:
    repo = _repo(tmp_path)

    assert _run(repo, "python", tmp_path / "absent.xml")[0] == 2


# ─── Flavor adapters ─────────────────────────────────────────────────────────


def test_vitest_ids_come_from_exact_describe_titles(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    report = _write(
        tmp_path / "vitest.xml",
        """\
        <testsuites tests="5">
          <testsuite name="tests/conformance/lifecycle.test.ts" tests="5">
            <testcase classname="lifecycle.test.ts" name="LIFE-001 &gt; constructs"/>
            <testcase classname="lifecycle.test.ts" name="LIFE-002 &gt; nested &gt; destructs"/>
            <testcase classname="lifecycle.test.ts" name="LIFE-003 &gt; waits">
              <skipped/>
            </testcase>
            <testcase classname="lifecycle.test.ts" name="LIFE-004 &gt; fails">
              <failure message="x"/>
            </testcase>
            <testcase classname="lifecycle.test.ts" name="mentions LIFE-004 in prose"/>
          </testsuite>
        </testsuites>
        """,
    )

    rc, data = _run(repo, "typescript", report)

    assert rc == 1
    assert {i: item["status"] for i, item in data["ids"].items()} == {
        "LIFE-001": "passed",
        "LIFE-002": "passed",
        "LIFE-003": "skipped",
        "LIFE-004": "failed",
    }
    assert len(data["ids"]["LIFE-004"]["cases"]) == 1  # prose never maps


def test_vitest_credits_a_six_letter_id(tmp_path: Path) -> None:
    # The execution check reads the six-letter RSTATE prefix (#2116).
    (tmp_path / "spec").mkdir()
    (tmp_path / "spec" / "12-conformance.md").write_text("### RSTATE-001\n", encoding="utf-8")
    report = _write(
        tmp_path / "vitest.xml",
        """\
        <testsuites tests="1">
          <testsuite name="tests/conformance/rstate.test.ts" tests="1">
            <testcase classname="rstate.test.ts" name="RSTATE-001 &gt; registers"/>
          </testsuite>
        </testsuites>
        """,
    )

    rc, data = _run(tmp_path, "typescript", report)

    assert rc == 0
    assert data["ids"]["RSTATE-001"]["status"] == "passed"


def test_vitest_file_load_failure_is_rejected(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    report = _write(
        tmp_path / "vitest.xml",
        '<testsuites><testsuite name="broken.test.ts" tests="1">'
        '<testcase classname="broken.test.ts" name="broken.test.ts">'
        '<failure message="Failed to load url ./missing.js"/></testcase>'
        "</testsuite></testsuites>",
    )

    assert _run(repo, "typescript", report)[0] == 2


CS_SOURCE = """\
namespace VMx.Conformance.Tests;

public sealed class LifecycleConformanceTests
{
    [Fact, Trait("Conformance", "LIFE-001")]
    public void LIFE_001_Constructs() { }

    // [Fact, Trait("Conformance", "LIFE-002")] commented out: never a marker
    [Theory, Trait("Conformance", "LIFE-002")]
    [InlineData(1)]
    [InlineData(2)]
    public async Task LIFE_002_Destructs(int value) { await Task.Yield(); }

    [Fact, Trait("Conformance", "LIFE-003")]
    [Trait("Conformance", "LIFE-004")]
    public void Shared_Test() { }

    private sealed class Probe { }
}
"""

TRX_NS = "http://microsoft.com/schemas/VisualStudio/TeamTest/2010"


PASSING = [
    ("LIFE_001_Constructs", "LIFE_001_Constructs", "Passed"),
    ("LIFE_002_Destructs(value: 1)", "LIFE_002_Destructs(value: 1)", "Passed"),
    ("LIFE_002_Destructs(value: 2)", "LIFE_002_Destructs(value: 2)", "Passed"),
    ("Shared_Test", "Shared_Test", "Passed"),
]


def _trx(
    results: list[tuple[str, str, str]],
    *,
    total: int | None = None,
    error: int = 0,
    class_name: str = "VMx.Conformance.Tests.LifecycleConformanceTests",
    framework: str = "net8.0",
) -> str:
    # dotnet test stores each test assembly under bin/<configuration>/<framework>/.
    storage = f"/work/langs/csharp/tests/VMx.Conformance.Tests/bin/Release/{framework}/x.dll"
    definitions = "".join(
        f'<UnitTest id="id{n}" name="{name}" storage="{storage}"><TestMethod className="'
        f'{class_name}, VMx.Conformance.Tests" name="{method}"/>'
        "</UnitTest>"
        for n, (name, method, _) in enumerate(results)
    )
    rows = "".join(
        f'<UnitTestResult testId="id{n}" testName="{name}" outcome="{outcome}"/>'
        for n, (name, _, outcome) in enumerate(results)
    )
    count = len(results) if total is None else total
    return (
        f'<TestRun xmlns="{TRX_NS}"><TestDefinitions>{definitions}</TestDefinitions>'
        f'<Results>{rows}</Results><ResultSummary outcome="Completed">'
        f'<Counters total="{count}" error="{error}"/></ResultSummary></TestRun>'
    )


def test_trx_cases_map_through_csharp_source_markers(tmp_path: Path) -> None:
    repo = _csharp_repo(tmp_path)
    _write(repo / CSHARP_CASES, CS_SOURCE)
    report = _write(
        tmp_path / "results.trx",
        _trx(
            [
                ("LIFE_001_Constructs", "LIFE_001_Constructs", "Passed"),
                ("LIFE_002_Destructs(value: 1)", "LIFE_002_Destructs(value: 1)", "Passed"),
                ("LIFE_002_Destructs(value: 2)", "LIFE_002_Destructs(value: 2)", "NotExecuted"),
                ("Shared_Test", "Shared_Test", "Failed"),
            ]
        ),
    )

    rc, data = _run(repo, "csharp", report)

    assert rc == 1
    assert {i: item["status"] for i, item in data["ids"].items()} == {
        "LIFE-001": "passed",
        "LIFE-002": "passed",
        "LIFE-003": "failed",
        "LIFE-004": "failed",
    }


def test_same_named_test_in_another_class_is_never_credited(tmp_path: Path) -> None:
    repo = _csharp_repo(tmp_path)
    _write(repo / CSHARP_CASES, CS_SOURCE)
    conformance = _write(
        tmp_path / "conformance.trx",
        _trx(
            [
                ("LIFE_001_Constructs", "LIFE_001_Constructs", "Passed"),
                ("LIFE_002_Destructs(value: 1)", "LIFE_002_Destructs(value: 1)", "Passed"),
                ("Shared_Test", "Shared_Test", "Passed"),
            ]
        ),
    )
    unit = _write(
        tmp_path / "unit.trx",
        _trx(
            [("LIFE_001_Constructs", "LIFE_001_Constructs", "Failed")],
            class_name="VMx.Tests.OtherTests",
        ),
    )

    rc, data = _run(repo, "csharp", conformance, unit)

    assert rc == 0
    assert data["ids"]["LIFE-001"]["cases"] == [
        {"case": "LIFE_001_Constructs", "outcome": "passed", "framework": "net8.0"}
    ]


def test_same_named_class_in_another_project_does_not_credit_a_skipped_id(
    tmp_path: Path,
) -> None:
    # #784: VMx.Tests holds a class and method with the conformance names.
    repo = _csharp_repo(tmp_path)
    _write(repo / CSHARP_CASES, CS_SOURCE)
    conformance = _write(
        tmp_path / "conformance.trx",
        _trx([("LIFE_001_Constructs", "LIFE_001_Constructs", "NotExecuted")]),
    )
    unit = _write(
        tmp_path / "unit.trx",
        _trx(
            [("LIFE_001_Constructs", "LIFE_001_Constructs", "Passed")],
            class_name="VMx.Tests.LifecycleConformanceTests",
        ),
    )

    _, data = _run(repo, "csharp", conformance, unit)

    assert data["ids"]["LIFE-001"]["status"] == "skipped"
    assert data["ids"]["LIFE-001"]["cases"] == [
        {"case": "LIFE_001_Constructs", "outcome": "skipped", "framework": "net8.0"}
    ]


def test_trx_host_error_and_count_mismatch_are_rejected(tmp_path: Path) -> None:
    repo = _csharp_repo(tmp_path)
    _write(repo / CSHARP_CASES, CS_SOURCE)
    passed = [("LIFE_001_Constructs", "LIFE_001_Constructs", "Passed")]

    crashed = _write(tmp_path / "crash.trx", _trx(passed, error=1))
    short = _write(tmp_path / "short.trx", _trx(passed, total=3))

    assert _run(repo, "csharp", crashed)[0] == 2
    assert _run(repo, "csharp", short)[0] == 2


def test_csharp_id_that_ran_on_one_framework_only_fails_the_gate(tmp_path: Path, capsys) -> None:
    repo = _csharp_repo(tmp_path, "net8.0;net9.0")
    _write(repo / CSHARP_CASES, CS_SOURCE)
    on_net8 = _write(tmp_path / "net8.trx", _trx(PASSING, framework="net8.0"))
    not_on_net9 = [("LIFE_001_Constructs", "LIFE_001_Constructs", "NotExecuted"), *PASSING[1:]]
    on_net9 = _write(tmp_path / "net9.trx", _trx(not_on_net9, framework="net9.0"))

    rc, data = _run(repo, "csharp", on_net8, on_net9)

    assert rc == 1
    assert {i: item["status"] for i, item in data["ids"].items()} == {
        "LIFE-001": "skipped",
        "LIFE-002": "passed",
        "LIFE-003": "passed",
        "LIFE-004": "passed",
    }
    assert "LIFE-001: skipped on net9.0 (LIFE_001_Constructs [skipped])" in capsys.readouterr().err


def test_csharp_framework_without_a_conformance_run_fails_and_is_named(
    tmp_path: Path, capsys
) -> None:
    repo = _csharp_repo(tmp_path, "net8.0;net9.0;net10.0")
    _write(repo / CSHARP_CASES, CS_SOURCE)
    reports = [
        _write(tmp_path / f"{framework}.trx", _trx(PASSING, framework=framework))
        for framework in ("net8.0", "net9.0")
    ]

    rc, data = _run(repo, "csharp", *reports)

    assert rc == 1
    assert data["ids"]["LIFE-001"]["frameworks"] == {
        "net8.0": "passed",
        "net9.0": "passed",
        "net10.0": "missing",
    }
    assert "LIFE-001: missing on net10.0" in capsys.readouterr().err


def test_csharp_without_the_conformance_project_is_rejected(tmp_path: Path) -> None:
    repo = _repo(tmp_path)  # no VMx.Conformance.Tests.csproj, so no target frameworks
    _write(repo / CSHARP_CASES, CS_SOURCE)
    report = _write(tmp_path / "results.trx", _trx(PASSING))

    assert _run(repo, "csharp", report)[0] == 2


SWIFT_SOURCE = """\
import XCTest

final class LifecycleTests: XCTestCase {
    private final class Probe: ComponentVMBase {}

    /// LIFE-001 — construct transitions
    func testConstructs() {}

    /// LIFE-002 — destruct transitions
    @MainActor
    func testDestructs() async {}

    // LIFE-003 prose mention without the em dash is not a marker
    /// LIFE-003 — skipped through XCTSkip
    func testSkips() throws {
        throw XCTSkip("probe")
    }
}

final class OtherTests: XCTestCase {
    /// LIFE-004 — same name in another class
    func testConstructs() {}
}
"""


def test_swift_xunit_cases_map_through_source_markers(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    _write(repo / "langs/swift/Tests/VMxTests/LifecycleTests.swift", SWIFT_SOURCE)
    report = _write(
        tmp_path / "xunit.xml",
        """\
        <testsuites>
          <testsuite name="TestResults" errors="0" tests="4" failures="1" time="1.0">
            <testcase classname="VMxTests.LifecycleTests" name="testConstructs" time="0.1"/>
            <testcase classname="VMxTests.LifecycleTests" name="testDestructs" time="0.1"/>
            <testcase classname="VMxTests.LifecycleTests" name="testSkips" time="0.1"/>
            <testcase classname="VMxTests.OtherTests" name="testConstructs" time="0.1">
              <failure message="x"/>
            </testcase>
          </testsuite>
        </testsuites>
        """,
    )

    rc, data = _run(repo, "swift", report)

    # SwiftPM writes the XCTSkip test with no child element, so the XML reads
    # it as passed; the source scan is what fails it.
    assert rc == 1
    assert {i: item["status"] for i, item in data["ids"].items()} == {
        "LIFE-001": "passed",
        "LIFE-002": "passed",
        "LIFE-003": "failed",
        "LIFE-004": "failed",  # the class disambiguates the shared name
    }


SWIFTPM_ALL_PASS = """\
<testsuites>
  <testsuite name="TestResults" errors="0" tests="4" failures="0" time="1.0">
    <testcase classname="VMxTests.LifecycleTests" name="testConstructs" time="0.1"/>
    <testcase classname="VMxTests.LifecycleTests" name="testDestructs" time="0.1"/>
    <testcase classname="VMxTests.LifecycleTests" name="testSkips" time="0.1"/>
    <testcase classname="VMxTests.OtherTests" name="testConstructs" time="0.1"/>
  </testsuite>
</testsuites>
"""


def test_swift_xctskip_in_a_marked_test_fails_the_id(tmp_path: Path, capsys) -> None:
    repo = _repo(tmp_path)
    _write(repo / "langs/swift/Tests/VMxTests/LifecycleTests.swift", SWIFT_SOURCE)
    report = _write(tmp_path / "xunit.xml", SWIFTPM_ALL_PASS)

    rc, data = _run(repo, "swift", report)

    assert rc == 1
    assert data["ids"]["LIFE-003"]["status"] == "failed"
    assert "LIFE-003: failed (XCTSkip at langs/swift/Tests/VMxTests/LifecycleTests.swift:" in (
        capsys.readouterr().err
    )


HELPER_SOURCE = """\
import XCTest

func requireLiveBackend() throws {
    throw XCTSkip("no backend")
}

final class HelperTests: XCTestCase {
    /// LIFE-001 — construct transitions
    func testConstructs() throws {
        try requireLiveBackend()
    }

    /// LIFE-002 — destruct transitions
    func testDestructs() {}

    /// LIFE-003 — passes on its own
    func testSkips() {}

    /// LIFE-004 — other
    func testOther() {}
}
"""


def test_swift_xctskip_in_an_unmarked_helper_names_the_file_and_line(
    tmp_path: Path, capsys
) -> None:
    repo = _repo(tmp_path)
    _write(repo / "langs/swift/Tests/VMxTests/HelperTests.swift", HELPER_SOURCE)
    report = _write(
        tmp_path / "xunit.xml",
        """\
        <testsuites>
          <testsuite name="TestResults" errors="0" tests="4" failures="0" time="1.0">
            <testcase classname="VMxTests.HelperTests" name="testConstructs" time="0.1"/>
            <testcase classname="VMxTests.HelperTests" name="testDestructs" time="0.1"/>
            <testcase classname="VMxTests.HelperTests" name="testSkips" time="0.1"/>
            <testcase classname="VMxTests.HelperTests" name="testOther" time="0.1"/>
          </testsuite>
        </testsuites>
        """,
    )

    rc, data = _run(repo, "swift", report)

    assert rc == 1
    assert {i: item["status"] for i, item in data["ids"].items()} == {
        "LIFE-001": "passed",
        "LIFE-002": "passed",
        "LIFE-003": "passed",
        "LIFE-004": "passed",
    }
    err = capsys.readouterr().err
    assert "langs/swift/Tests/VMxTests/HelperTests.swift:4: XCTSkip outside" in err


def test_swift_block_commented_test_maps_to_no_entry(tmp_path: Path) -> None:
    directory = tmp_path / "VMxTests"
    _write(
        directory / "LifecycleTests.swift",
        """\
        import XCTest

        final class LifecycleTests: XCTestCase {
            /*
            /// LIFE-001 — disabled
            func testLife001Disabled() {}
            */

            /// LIFE-002 — live
            func testLife002Live() {}
        }
        """,
    )

    assert cce.map_swift(directory) == {("LifecycleTests", "testLife002Live"): {"LIFE-002"}}


RUST_SOURCE = """\
/// LIFE-001 — construct transitions
#[test]
fn life_001_constructs() {}

/// LIFE-002 — destruct transitions
#[test]
fn life_002_destructs() {}

/* /// LIFE-003 — block-commented, never a marker
#[test]
fn life_003_hidden() {} */

/// LIFE-003 — ignored
#[test]
#[ignore]
fn life_003_ignored() {}
"""


def test_libtest_output_maps_through_rust_source_markers(tmp_path: Path) -> None:
    repo = _repo(tmp_path)
    _write(repo / "langs/rust/tests/conformance/lifecycle.rs", RUST_SOURCE)
    report = _write(
        tmp_path / "cargo-test.log",
        """\
        running 3 tests
        test conformance::lifecycle::life_001_constructs ... ok
        test conformance::lifecycle::life_002_destructs ... FAILED
        test conformance::lifecycle::life_003_ignored ... ignored, slow

        test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out

        running 1 test
        test src/lib.rs - Thing (line 3) - compile fail ... ok

        test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
        """,
    )

    rc, data = _run(repo, "rust", report)

    assert rc == 1
    assert {i: item["status"] for i, item in data["ids"].items()} == {
        "LIFE-001": "passed",
        "LIFE-002": "failed",
        "LIFE-003": "skipped",
        "LIFE-004": "missing",
    }


def test_src_unit_test_sharing_the_file_stem_does_not_credit_a_skipped_id(
    tmp_path: Path,
) -> None:
    # #784: src/lifecycle.rs holds a unit test with the conformance function name.
    repo = _repo(tmp_path)
    _write(repo / "langs/rust/tests/conformance/lifecycle.rs", RUST_SOURCE)
    report = _write(
        tmp_path / "cargo-test.log",
        """\
        running 1 test
        test lifecycle::tests::life_003_ignored ... ok

        test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

        running 1 test
        test conformance::lifecycle::life_003_ignored ... ignored

        test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
        """,
    )

    _, data = _run(repo, "rust", report)

    assert data["ids"]["LIFE-003"]["status"] == "skipped"


@pytest.mark.parametrize(
    "log",
    [
        "running 2 tests\ntest conformance::lifecycle::life_001_constructs ... ok\n",
        "running 2 tests\ntest conformance::lifecycle::life_001_constructs ... ok\n\n"
        "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n",
        "error[E0425]: cannot find value `x` in this scope\nerror: could not compile `vmx`\n",
    ],
    ids=["truncated", "count-mismatch", "build-failure"],
)
def test_untrustworthy_libtest_output_is_rejected(tmp_path: Path, log: str) -> None:
    repo = _repo(tmp_path)
    _write(repo / "langs/rust/tests/conformance/lifecycle.rs", RUST_SOURCE)
    report = _write(tmp_path / "cargo-test.log", log)

    assert _run(repo, "rust", report)[0] == 2


def test_marker_without_a_test_function_is_rejected(tmp_path: Path) -> None:
    repo = _csharp_repo(tmp_path)
    _write(
        repo / "langs/csharp/tests/VMx.Conformance.Tests/Broken.cs",
        'public sealed class Broken\n{\n    [Fact, Trait("Conformance", "LIFE-001")]\n}\n',
    )
    report = _write(tmp_path / "results.trx", _trx([("A", "A", "Passed")]))

    assert _run(repo, "csharp", report)[0] == 2


# ─── The real catalog ───────────────────────────────────────────────────────


EXEMPTION_CATALOG = """\
### FORM-043

### FORM-044

> Exemptions: Swift structural; Rust variant, debug-only.
"""


def _exemption_repo(tmp_path: Path, catalog: str = EXEMPTION_CATALOG) -> Path:
    repo = _repo(tmp_path)
    _write(repo / "spec/12-conformance.md", catalog)
    return repo


def test_swift_evidence_marks_an_exempt_id(tmp_path: Path, capsys) -> None:
    repo = _exemption_repo(tmp_path)
    _write(
        repo / "langs/swift/Tests/VMxTests/FormTests.swift",
        """\
        final class FormTests: XCTestCase {
            /// FORM-043 — a plain ID
            func testForm043() {}

            /// FORM-044 — an exempt ID
            func testForm044() {}
        }
        """,
    )
    report = _write(
        tmp_path / "xunit.xml",
        """\
        <testsuites>
          <testsuite name="TestResults" errors="0" tests="2" failures="0" time="1.0">
            <testcase classname="VMxTests.FormTests" name="testForm043" time="0.1"/>
            <testcase classname="VMxTests.FormTests" name="testForm044" time="0.1"/>
          </testsuite>
        </testsuites>
        """,
    )

    rc, data = _run(repo, "swift", report)

    assert rc == 0
    assert data["ids"]["FORM-044"]["status"] == "passed"
    assert data["ids"]["FORM-044"]["exemption"] == ["structural"]
    assert "exemption" not in data["ids"]["FORM-043"]
    assert "2/2 passed, 0 failed, 0 skipped, 0 missing, 1 exempt (2 " in capsys.readouterr().out


def test_rust_evidence_lists_each_exemption_kind_and_counts_a_failed_id(
    tmp_path: Path, capsys
) -> None:
    repo = _exemption_repo(tmp_path)
    _write(
        repo / "langs/rust/tests/conformance/forms.rs",
        """\
        /// FORM-043 — a plain ID
        #[test]
        fn form_043() {}

        /// FORM-044 — an exempt ID
        #[test]
        fn form_044() {}
        """,
    )
    report = _write(
        tmp_path / "cargo-test.log",
        """\
        running 2 tests
        test conformance::forms::form_043 ... ok
        test conformance::forms::form_044 ... FAILED

        test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
        """,
    )

    rc, data = _run(repo, "rust", report)

    # An exemption never turns a failed ID into a pass.
    assert rc == 1
    assert data["ids"]["FORM-044"]["status"] == "failed"
    assert data["ids"]["FORM-044"]["exemption"] == ["variant", "debug-only"]
    assert "1 failed, 0 skipped, 0 missing, 1 exempt (2 " in capsys.readouterr().out


def test_flavor_that_no_line_names_has_no_exempt_id(tmp_path: Path, capsys) -> None:
    repo = _exemption_repo(tmp_path)
    report = _pytest_report(
        tmp_path, _pytest_case("test_a", "FORM-043"), _pytest_case("test_b", "FORM-044")
    )

    rc, data = _run(repo, "python", report)

    assert rc == 0
    assert all("exemption" not in item for item in data["ids"].values())
    assert "0 missing, 0 exempt (2 " in capsys.readouterr().out


def test_unknown_exemption_kind_is_rejected(tmp_path: Path, capsys) -> None:
    catalog = EXEMPTION_CATALOG.replace("structural", "structral")
    repo = _exemption_repo(tmp_path, catalog)
    report = _pytest_report(tmp_path, _pytest_case("test_a", "FORM-043"))

    assert _run(repo, "python", report)[0] == 2
    err = capsys.readouterr().err
    assert err.startswith("ERROR: ")
    assert "12-conformance.md:5: FORM-044: unknown exemption kind 'structral' for Swift" in err


@pytest.mark.parametrize("skipped", [False, True], ids=["all-pass", "one-skipped"])
def test_real_catalog_requires_every_library_id(tmp_path: Path, skipped: bool) -> None:
    required = sorted(cm.parse_catalog_ids(cce.REPO_ROOT / cce.CATALOG_REL))
    assert len(required) > 400
    cases = [
        _pytest_case(f"test_{n}", ident, "<skipped/>" if skipped and n == 0 else "")
        for n, ident in enumerate(required)
    ]
    report = _pytest_report(tmp_path, *cases)

    rc = cce.check("python", [report], evidence_path=tmp_path / "evidence.json")

    assert rc == (1 if skipped else 0)


def test_swift_skip_inside_a_nested_block_comment_is_ignored(tmp_path: Path) -> None:
    directory = tmp_path / "VMxTests"
    _write(
        directory / "LifecycleTests.swift",
        """\
        import XCTest

        final class LifecycleTests: XCTestCase {
            /// LIFE-002 — destruct transitions
            func testLife002Live() throws {
                /* outer /* inner */
                throw XCTSkip("disabled")
                */
                XCTAssertTrue(true)
            }
        }
        """,
    )
    mapping = cce.map_swift(directory)
    assert mapping == {("LifecycleTests", "testLife002Live"): {"LIFE-002"}}
    assert cce.find_swift_skips(directory, mapping, tmp_path) == []
