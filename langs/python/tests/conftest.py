"""Top-level pytest configuration for the vmx test suite."""

from __future__ import annotations

import os
import sys
import sysconfig

import pytest

from vmx._reactive.command_tracking import _set_tracked_predicates
from vmx._reactive.native import _set_native_tracking


def pytest_configure(config: pytest.Config) -> None:
    """Turn the internal switches on for the session: native tracking when
    ``VMX_TEST_NATIVE_TRACKING=1`` (#2129), tracked predicates when
    ``VMX_TEST_TRACKED_PREDICATES=1`` (#2139).

    The library reads no environment variable; the switches stay off by
    default until #2168 and #1580 turn them on.
    """
    if os.environ.get("VMX_TEST_NATIVE_TRACKING") == "1":
        _set_native_tracking(True)
    if os.environ.get("VMX_TEST_TRACKED_PREDICATES") == "1":
        _set_tracked_predicates(True)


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
