"""Top-level pytest configuration for the vmx test suite."""

from __future__ import annotations

import sys
import sysconfig

import pytest


def pytest_sessionfinish(session: pytest.Session, exitstatus: int) -> None:
    """Fail a free-threaded run whose GIL was turned back on by an import (#1867)."""
    if sysconfig.get_config_var("Py_GIL_DISABLED") != 1:
        return
    enabled = bool(getattr(sys, "_is_gil_enabled")())  # noqa: B009 - absent before 3.13
    print(f"\nfree-threaded build: GIL enabled at session end = {enabled}")
    if enabled:
        session.exitstatus = 1


def pytest_collection_modifyitems(items: list[pytest.Item]) -> None:
    # Record each conformance marker as a test property so the JUnit report
    # names the catalog IDs a case executed (tools/check-conformance-execution.py).
    for item in items:
        for marker in item.iter_markers("conformance"):
            item.user_properties.append(("conformance", marker.args[0]))
