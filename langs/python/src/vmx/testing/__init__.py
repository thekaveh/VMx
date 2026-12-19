"""Test-runner-neutral helpers.

Import them from ``vmx.testing``. The root ``vmx`` package does not re-export them.
"""

from __future__ import annotations

from vmx.testing._dispatcher import ManualDispatcher
from vmx.testing._recorders import (
    CollectionChangeRecorder,
    PropertyChangeRecorder,
    record_collection_changes,
    record_property_changes,
)
from vmx.testing._services import TestServices, create_test_services

__all__ = [
    "CollectionChangeRecorder",
    "ManualDispatcher",
    "PropertyChangeRecorder",
    "TestServices",
    "create_test_services",
    "record_collection_changes",
    "record_property_changes",
]
