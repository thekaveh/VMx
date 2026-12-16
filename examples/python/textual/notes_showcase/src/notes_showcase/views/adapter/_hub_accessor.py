"""Internal helper — resolve a VM's :class:`MessageHub`.

Every VMx VM exposes its injected hub as the public, read-only ``hub`` property
(ADR-0090). The adapter reads only that property. It never reads the private
``_hub`` attribute. Only the tree-structure bridge needs the hub; the other
bridges read the VM's ``property_changed`` stream.
"""

from __future__ import annotations

from typing import Any, cast

from vmx.services.message_hub import MessageHub


def resolve_hub(vm: Any) -> MessageHub[Any]:
    """Return *vm*'s public ``hub``, or raise :class:`AttributeError` if it has none.

    Raising at bind time gives a clearer trace than a silent no-op subscription.
    """
    hub = getattr(vm, "hub", None)
    if hub is None:
        raise AttributeError(
            f"VM {vm!r} exposes no public 'hub' property; adapter bridges cannot subscribe."
        )
    return cast(MessageHub[Any], hub)
