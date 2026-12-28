"""The development switch of the reactive graph and its test override (proposal R19.11, R19.13).

The diagnostics of a node owner are on when its hub has development
diagnostics on (R19.11): the owner supplies that value. A node with no owner
takes ``sys.flags.dev_mode``, the default of ``MessageHub`` since ADR-0256.
While the process-wide override is set, it decides for every owner and every
drain (R19.13). The switch gates the drain bound (R9.6) and the reports of
``vmx._reactive.diagnostics``.
"""

from __future__ import annotations

import sys
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from vmx._reactive.graph import NodeOwner

_override: bool | None = None


def set_development_diagnostics(enabled: bool | None) -> None:
    """Override the switch for every owner and every drain; ``None`` restores R19.11 (R19.13).

    A test that sets the override resets it.
    """
    global _override
    _override = enabled


def development_diagnostics_for(owner: NodeOwner | None) -> bool:
    """True while the diagnostics are on for a drain whose bound owner is *owner* (R19.11)."""
    if _override is not None:
        return _override
    if owner is None:
        return bool(sys.flags.dev_mode)
    return owner.development_diagnostics
