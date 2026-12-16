"""Tests for the deployed-documentation comparison (#1873)."""

from __future__ import annotations

import pytest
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
