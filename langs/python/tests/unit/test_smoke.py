"""Smoke tests — verify the package imports cleanly and exposes expected metadata."""

import vmx


def test_vmx_has_version() -> None:
    assert isinstance(vmx.__version__, str)
    assert len(vmx.__version__) > 0


def test_vmx_has_min_spec_version() -> None:
    assert isinstance(vmx.__min_spec_version__, str)
    assert len(vmx.__min_spec_version__) > 0


def test_package_root_does_not_expose_the_private_component_base() -> None:
    """The package root exports ComponentVMBase and does not bind the private alias."""
    assert not hasattr(vmx, "_ComponentVMBase")


def test_component_base_is_exported_under_one_identity() -> None:
    from vmx.components import ComponentVMBase
    from vmx.components.base import _ComponentVMBase

    assert vmx.ComponentVMBase is ComponentVMBase is _ComponentVMBase
    assert ComponentVMBase in vmx.ComponentVM.__mro__


def test_message_protocol_importable_via_subpackage() -> None:
    """Verifies the vmx.messages re-export chain (not just the implementation module)."""
    from vmx.messages import Message, TypedMessage

    assert Message is not None
    assert TypedMessage is not None


def test_message_hub_protocol_importable_via_subpackage() -> None:
    """Verifies the vmx.services re-export chain."""
    from vmx.services import MessageHub

    assert MessageHub is not None
