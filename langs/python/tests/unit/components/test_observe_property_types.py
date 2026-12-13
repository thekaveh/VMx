"""Static typing of observe_property (spec chapter 05 §2.4, ADR-0335).

The getter form returns a stream of the getter's type; without a getter the
stream is untyped. These tests run mypy --strict over a small consumer module.
"""

from __future__ import annotations

import textwrap
from pathlib import Path

from mypy import api as mypy_api

_PRELUDE = """\
from __future__ import annotations

import reactivex as rx

from vmx import MessageHub, RxDispatcher, observe_property
from vmx.components import ComponentVM


class PanelVM(ComponentVM):
    def __init__(self) -> None:
        super().__init__(
            name="panel", hint="", hub=MessageHub(), dispatcher=RxDispatcher.immediate()
        )
        self.count: int = 0

"""


def _run_mypy(tmp_path: Path, body: str) -> tuple[int, str]:
    module = tmp_path / "consumer.py"
    module.write_text(_PRELUDE + textwrap.indent(textwrap.dedent(body), " " * 8))
    stdout, stderr, status = mypy_api.run(
        ["--strict", "--no-incremental", "--cache-dir", str(tmp_path / ".mypy_cache"), str(module)]
    )
    return status, stdout + stderr


def test_getter_form_returns_the_getter_type(tmp_path: Path) -> None:
    status, output = _run_mypy(
        tmp_path,
        """
        stream: rx.Observable[int] = observe_property(self, "count", lambda vm: vm.count)
        """,
    )

    assert status == 0, output


def test_getter_form_rejects_an_unrelated_stream_type(tmp_path: Path) -> None:
    status, output = _run_mypy(
        tmp_path,
        """
        stream: rx.Observable[str] = observe_property(self, "count", lambda vm: vm.count)
        """,
    )

    assert status == 1, output
    assert 'has incompatible type "Callable[[PanelVM], int]"' in output


def test_getter_form_rejects_a_getter_reading_a_missing_attribute(tmp_path: Path) -> None:
    status, output = _run_mypy(
        tmp_path,
        """
        stream = observe_property(self, "count", lambda vm: vm.missing)
        """,
    )

    assert status == 1, output
    assert "has no attribute" in output


def test_getterless_form_is_an_untyped_stream(tmp_path: Path) -> None:
    status, output = _run_mypy(
        tmp_path,
        """
        stream: rx.Observable[int] = observe_property(self, "count")
        """,
    )

    assert status == 0, output
