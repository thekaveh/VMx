"""Static typing of the parameterized command (#1594).

``RelayCommandOf[T]`` types its task, predicate and blocked-reason function with
``T``, and ``execute``, ``can_execute`` and ``blocked_reason`` require an argument
(spec/04-commands.md). These tests run ``mypy --strict`` over a small consumer
module.
"""

from __future__ import annotations

import textwrap
from pathlib import Path

from mypy import api as mypy_api

_PRELUDE = """\
from __future__ import annotations

from vmx.commands import RelayCommandOf


def handler(title: str) -> None:
    pass


def pred(title: str) -> bool:
    return bool(title)


def reason(title: str) -> str | None:
    return None if title else "empty"


def wide(title: str | None) -> None:
    pass

"""


def _run_mypy(tmp_path: Path, body: str) -> tuple[int, str]:
    module = tmp_path / "consumer.py"
    module.write_text(_PRELUDE + textwrap.dedent(body))
    stdout, stderr, status = mypy_api.run(
        ["--strict", "--no-incremental", "--cache-dir", str(tmp_path / ".mypy_cache"), str(module)]
    )
    return status, stdout + stderr


def test_a_handler_typed_with_t_type_checks(tmp_path: Path) -> None:
    status, output = _run_mypy(
        tmp_path,
        """
        cmd = (
            RelayCommandOf[str].builder().task(handler).predicate(pred).blocked_reason(reason).build()
        )
        cmd.execute("title")
        """,
    )

    assert status == 0, output


def test_a_handler_that_accepts_none_still_type_checks(tmp_path: Path) -> None:
    status, output = _run_mypy(
        tmp_path,
        """
        cmd = RelayCommandOf[str].builder().task(wide).build()
        cmd.execute("title")
        """,
    )

    assert status == 0, output


def test_a_call_without_an_argument_is_a_type_error(tmp_path: Path) -> None:
    status, output = _run_mypy(
        tmp_path,
        """
        cmd = RelayCommandOf[str].builder().task(handler).build()
        cmd.execute()
        cmd.blocked_reason()
        """,
    )

    assert status != 0, output
    assert "call-arg" in output, output
