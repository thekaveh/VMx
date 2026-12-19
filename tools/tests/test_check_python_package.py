"""Contract tests for Python archive safety and exact inventories."""

import check_python_package as cpp
import pytest


@pytest.mark.parametrize("name", ["../secret", "/absolute", "vmx\\escape.py"])
def test_archive_names_reject_unsafe_paths(name: str) -> None:
    with pytest.raises(ValueError, match="unsafe"):
        cpp._safe_unique([name])


def test_archive_names_reject_duplicates() -> None:
    with pytest.raises(ValueError, match="duplicate"):
        cpp._safe_unique(["vmx/__init__.py", "vmx/__init__.py"])


@pytest.mark.parametrize(
    ("actual", "message"),
    [
        ({"vmx/__init__.py"}, "missing"),
        ({"vmx/__init__.py", "vmx/extra.py", "vmx/py.typed"}, "unexpected"),
    ],
)
def test_exact_inventory_rejects_missing_and_unexpected(actual: set[str], message: str) -> None:
    with pytest.raises(ValueError, match=message):
        cpp._exact(actual, {"vmx/__init__.py", "vmx/py.typed"}, "wheel")


def test_metadata_rejects_a_published_extra() -> None:
    # #1869: maintainer tooling is a dependency group, so a published extra is an error.
    raw = b"Metadata-Version: 2.4\nName: vmx\nVersion: 1.0.0\nProvides-Extra: tools\n"
    with pytest.raises(ValueError, match="declares extras"):
        cpp._metadata(raw, "1.0.0", "wheel")


def test_metadata_without_extras_is_accepted() -> None:
    raw = b"Metadata-Version: 2.4\nName: vmx\nVersion: 1.0.0\n"
    assert cpp._metadata(raw, "1.0.0", "wheel") is None
