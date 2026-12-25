"""A recipe shown in docs/content/primitives/viewmodel-families/specialized/form-vm.md.

`make docs-check` keeps the page equal to the docs-snippet regions.
No conformance ID (a recipe; #381).
"""

from __future__ import annotations

import dataclasses
import re
from collections.abc import Callable
from typing import Any, TypeVar

import pytest

from vmx import FormVM

TM = TypeVar("TM")

# docs-snippet:start validation-rules
Rule = Callable[[TM], str | None]


def first_error(*rules: Rule[TM]) -> Rule[TM]:
    """The first failing rule wins; the rules after it do not run."""

    def rule(model: TM) -> str | None:
        for each in rules:
            error = each(model)
            if error is not None:
                return error
        return None

    return rule


def when(condition: Callable[[TM], bool], rule: Rule[TM]) -> Rule[TM]:
    """Runs ``rule`` only while ``condition`` holds."""
    return lambda model: rule(model) if condition(model) else None


def required(*fields: str, message: str = "Required") -> dict[str, Rule[Any]]:
    """One "Required" validator for each named text field."""

    def rule_for(field: str) -> Rule[Any]:
        return lambda model: message if not str(getattr(model, field)).strip() else None

    return {field: rule_for(field) for field in fields}


# docs-snippet:end validation-rules


@dataclasses.dataclass(frozen=True)
class Connection:
    bucket: str = ""
    region: str = ""
    endpoint: str = ""
    custom_port: bool = False
    port: int = 0


async def _save(model: Connection) -> None:
    pass


def _form() -> FormVM[Connection]:
    # docs-snippet:start validation-rules-usage
    form = FormVM(
        initial=Connection(),
        persister=_save,
        validators={
            **required("bucket", "region"),
            # Fail fast: the URL rule runs only when the field is not empty.
            "endpoint": first_error(
                lambda m: "Required" if not m.endpoint.strip() else None,
                lambda m: None if re.fullmatch(r"https?://\S+", m.endpoint) else "Not a URL",
            ),
            "port": when(
                lambda m: m.custom_port,
                lambda m: None if 0 < m.port < 65_536 else "Out of range",
            ),
        },
    )
    # docs-snippet:end validation-rules-usage
    return form


def test_required_gives_one_error_per_named_field() -> None:
    form = _form()
    assert form.errors == {"bucket": "Required", "region": "Required", "endpoint": "Required"}
    form.set_model(dataclasses.replace(form.model, endpoint="s3.example"))
    assert form.field_error("endpoint") == "Not a URL"
    form.set_model(dataclasses.replace(form.model, endpoint="https://"))
    assert form.field_error("endpoint") == "Not a URL"
    form.set_model(dataclasses.replace(form.model, endpoint="https://s3.example"))
    assert form.field_error("endpoint") is None
    form.dispose()


def test_first_error_stops_at_the_first_failing_rule() -> None:
    calls: list[str] = []

    def second(model: Connection) -> str | None:
        calls.append(model.endpoint)
        return "second"

    rule = first_error(lambda m: "first" if not m.endpoint else None, second)
    assert rule(Connection()) == "first"
    assert calls == []
    assert rule(Connection(endpoint="x")) == "second"
    no_rules: Rule[Connection] = first_error()
    assert no_rules(Connection()) is None


def test_when_runs_its_rule_only_while_the_condition_holds() -> None:
    form = _form()
    assert form.field_error("port") is None
    form.set_model(dataclasses.replace(form.model, custom_port=True))
    assert form.field_error("port") == "Out of range"
    form.set_model(dataclasses.replace(form.model, port=9000))
    assert form.field_error("port") is None
    form.dispose()


def test_a_raising_rule_fails_the_update_and_leaves_the_form_unchanged() -> None:
    def explode(model: Connection) -> str | None:
        if model.bucket == "boom":
            raise RuntimeError("rule failed")
        return None

    form = FormVM(
        initial=Connection(bucket="b"), persister=_save, validators={"bucket": first_error(explode)}
    )
    with pytest.raises(RuntimeError, match="rule failed"):
        form.set_model(dataclasses.replace(form.model, bucket="boom"))
    assert form.model.bucket == "b"
    form.dispose()
