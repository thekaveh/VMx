"""Tests for the deployed-documentation comparison (#1873)."""

from __future__ import annotations

import urllib.error

import pytest
from scripts.docs import check_deployed
from scripts.docs.check_deployed import expected_revision, site_is_current

A = "a" * 40
B = "b" * 40
C = "c" * 40


def _run(event: str, conclusion: str | None, head: str) -> dict[str, object]:
    return {"event": event, "conclusion": conclusion, "head_sha": head}


def test_expected_is_the_newest_run_that_published() -> None:
    runs = [
        _run("push", "cancelled", A),
        _run("pull_request", "success", B),
        _run("workflow_dispatch", "skipped", A),
        _run("push", "success", C),
    ]
    assert expected_revision(runs) == C


def test_a_failed_publish_counts_as_drift_not_as_skipped() -> None:
    runs = [_run("push", "failure", A), _run("push", "success", B)]
    assert expected_revision(runs) == A


def test_only_pull_request_runs_have_no_publishing_run() -> None:
    with pytest.raises(ValueError, match="no completed publishing run"):
        expected_revision([_run("pull_request", "success", A)])


def test_site_must_serve_exactly_the_expected_revision() -> None:
    assert site_is_current(A + "\n", A)
    assert not site_is_current(B + "\n", A)


def _publishing_run(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(check_deployed, "_runs", lambda workflow: [_run("push", "success", A)])


def test_a_missing_revision_file_is_reported_without_a_traceback(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    _publishing_run(monkeypatch)

    def not_found(request: object, timeout: float) -> object:
        raise urllib.error.HTTPError(check_deployed.SITE_REVISION_URL, 404, "Not Found", None, None)

    monkeypatch.setattr(check_deployed.urllib.request, "urlopen", not_found)

    assert check_deployed.main(["site"]) == 1
    assert f"site serves no revision.txt (HTTP 404), expected {A}" in capsys.readouterr().err


@pytest.mark.parametrize(
    "error",
    [urllib.error.URLError("name resolution failed"), TimeoutError("The read operation timed out")],
)
def test_a_network_error_is_reported_without_a_traceback(
    error: OSError, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    _publishing_run(monkeypatch)

    def unreachable(request: object, timeout: float) -> object:
        raise error

    monkeypatch.setattr(check_deployed.urllib.request, "urlopen", unreachable)

    assert check_deployed.main(["site"]) == 1
    assert "cannot read" in capsys.readouterr().err
