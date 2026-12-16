"""RxDispatcher exposes the asyncio loop it owns; an immediate dispatcher has none."""

from __future__ import annotations

import asyncio

from vmx.services.dispatcher import RxDispatcher


def test_vmx_076_immediate_dispatcher_has_no_loop() -> None:
    assert RxDispatcher.immediate().loop is None


def test_vmx_076_asyncio_dispatcher_exposes_loop() -> None:
    explicit = asyncio.new_event_loop()
    try:
        d = RxDispatcher.asyncio(explicit)
        assert d.loop is explicit
    finally:
        explicit.close()

    created = RxDispatcher.asyncio()
    try:
        assert created.loop is not None
    finally:
        # The factory created this loop; the public accessor lets the caller
        # close it instead of reaching into a private scheduler attribute.
        assert created.loop is not None
        created.loop.close()
