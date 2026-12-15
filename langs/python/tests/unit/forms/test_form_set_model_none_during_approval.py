"""FormVM.set_model(None) during an approval raises to the caller."""

from __future__ import annotations

from dataclasses import dataclass

import pytest

from vmx.forms.form_vm import FormVM


@dataclass
class _Model:
    value: str


async def _noop(_model: _Model) -> None:
    return None


@pytest.mark.asyncio
async def test_set_model_none_during_approval_raises_to_the_caller() -> None:
    form = FormVM(
        _Model("saved"),
        _noop,
        validators={"value": lambda model: "required" if not model.value else None},
        reset_on_approved=lambda _: _Model(""),
    )
    raised: list[type[BaseException]] = []

    def observer(_errors: object) -> None:
        try:
            form.set_model(None)  # type: ignore[arg-type]
        except ValueError as error:
            raised.append(type(error))

    form.errors_changed.subscribe(observer)

    await form.approve_async()

    assert raised == [ValueError]
