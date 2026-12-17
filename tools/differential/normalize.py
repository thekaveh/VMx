"""Map a flavor's raw outcome to the oracle's class; anything unlisted is a mismatch."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

TABLE_FILE = Path(__file__).with_name("normalization.json")
_ROWS: list[dict[str, Any]] = json.loads(TABLE_FILE.read_text(encoding="utf-8"))
_TABLE = {(row["domain"], row["flavor"], row["raw"]): row for row in _ROWS}
IDENTITY = ("ok", "not_run")


def _row(domain: str, flavor: str, raw: str) -> dict[str, Any] | None:
    return _TABLE.get((domain, flavor, raw)) or _TABLE.get((domain, "both", raw))


def normalize(domain: str, flavor: str, raw: str) -> str:
    if raw in IDENTITY:
        return raw
    row = _row(domain, flavor, raw)
    return row["class"] if row else "unexpected"


def cite_for(domain: str, flavor: str, raw: str) -> str | None:
    row = _row(domain, flavor, raw)
    return row["cite"] if row else None
