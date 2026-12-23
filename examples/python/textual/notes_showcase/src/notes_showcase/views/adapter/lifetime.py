"""Bindings that a Textual widget owns from mount to unmount."""

from __future__ import annotations

from typing import cast

from reactivex.abc import DisposableBase
from reactivex.disposable import CompositeDisposable
from textual.widget import Widget


# docs-snippet:start binding-owner
class BindingOwner:
    """Mix into a Textual widget: the bindings it holds are disposed at unmount.

    Call ``hold`` in ``on_mount``, which runs again when the widget is mounted again.

    Textual calls the ``_on_unmount`` handler of every class in the widget's
    MRO, so a subclass may define its own ``on_unmount`` without calling
    ``super()``. ``event.prevent_default()`` in that handler skips the disposal.
    """

    _vm_bindings: CompositeDisposable | None = None

    def hold(self, *bindings: DisposableBase) -> None:
        """Keeps each binding until this widget unmounts; after that, disposes it at once."""
        held = self._vm_bindings
        if held is None or (held.is_disposed and cast(Widget, self).is_attached):
            held = self._vm_bindings = CompositeDisposable()  # first mount, or mounted again
        for binding in bindings:
            held.add(binding)  # a disposed set disposes what is added to it

    def _on_unmount(self) -> None:
        if self._vm_bindings is None:
            self._vm_bindings = CompositeDisposable()
        self._vm_bindings.dispose()


# docs-snippet:end binding-owner
