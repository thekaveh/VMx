"""Test support for keyed resources (R14).

``Owner`` is the prototype's keyed owner: state ``topic`` (the key) and
``hidden`` (the enable, inverted), and a loader whose loads the test ends. An
intent of the resource is a coroutine, so a test awaits :func:`settle` after
each step that starts or ends a load.
"""

from __future__ import annotations

import asyncio
from collections.abc import Callable, Iterable
from typing import Any

from tests.unit.reactive.vm_support import services
from vmx._reactive.registration import StateWriter
from vmx.components.component_vm import ComponentVM
from vmx.services.message_hub import MessageHub
from vmx.state.async_resource_vm import AsyncResourceReady, AsyncResourceVM


async def settle() -> None:
    """Let every task that is ready run until it waits for the test."""
    for _ in range(10):
        await asyncio.sleep(0)


class Loads:
    """The calls of a loader: their keys, and the futures that end them, in call order."""

    def __init__(self, keys: Iterable[Any] = ()) -> None:
        self.keys: list[Any] = list(keys)
        self.results: list[asyncio.Future[Any]] = []
        #: A stubborn load ignores its cancellation, so it can still end later.
        self.stubborn = False

    async def load(self, key: Any) -> Any:
        result: asyncio.Future[Any] = asyncio.get_running_loop().create_future()
        self.keys.append(key)
        self.results.append(result)
        while True:
            try:
                return await asyncio.shield(result)
            except asyncio.CancelledError:
                if not self.stubborn:
                    raise

    async def finish(self, index: int = -1) -> None:
        self.results[index].set_result(f"data({self.keys[index]})")
        await settle()

    async def fail(self, index: int = -1) -> None:
        self.results[index].set_exception(RuntimeError("offline"))
        await settle()


class Owner(ComponentVM):
    """A keyed resource ``query`` over ``topic``, enabled while not ``hidden``."""

    topic: str
    hidden: bool

    def __init__(self, hub: MessageHub | None = None, **options: Any) -> None:
        super().__init__(name="owner", **services(hub))
        self.set: StateWriter = self._observable(topic="t1", hidden=False)
        self.loads = Loads()
        self.query: AsyncResourceVM[Any] = self._keyed_resource(
            **{
                "key": lambda: self.topic,
                "enabled": lambda: not self.hidden,
                "load": self.loads.load,
                **options,
            }
        )
        self._computed("text")

    @property
    def text(self) -> str:
        return text(self.query)


def text(resource: AsyncResourceVM[Any]) -> str:
    """The value of a Ready resource, else the name of its status."""
    state = resource.state
    return str(state.value) if isinstance(state, AsyncResourceReady) else state.status.value


async def constructed(hub: MessageHub | None = None, **options: Any) -> Owner:
    """An owner whose first load runs, unless ``auto_load=False``."""
    vm = Owner(hub, **{"auto_load": True, **options})
    vm.construct()
    await settle()
    return vm


async def loaded(vm: Owner) -> Owner:
    """Construct *vm* and end its first load, of ``t1``."""
    vm.construct()
    await settle()
    await vm.loads.finish()
    assert (vm.loads.keys, vm.text) == (["t1"], "data(t1)")
    return vm


async def ready(hub: MessageHub | None = None, **options: Any) -> Owner:
    """An owner whose first load, of ``t1``, ended."""
    return await loaded(Owner(hub, **{"auto_load": True, **options}))


def on_state(resource: AsyncResourceVM[Any], status: str, action: Callable[[], None]) -> None:
    """Call *action* at each ``state`` message of *resource* while it has *status*."""

    def on_next(message: object) -> None:
        if (
            getattr(message, "sender", None) is resource
            and getattr(message, "property_name", None) == "state"
            and resource.state.status.value == status
        ):
            action()

    resource.hub.messages.subscribe(on_next)
