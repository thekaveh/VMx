"""Seeded trace generation for the two pilot domains."""

from __future__ import annotations

from typing import Any

from differential.oracle import collection_apply
from differential.rng import SplitMix64

ITEMS = ("a", "b", "c", "d")
LIFECYCLE_OPS = ("construct", "destruct", "reconstruct")
INNER_OPS = ("construct", "destruct", "reconstruct", "dispose")
COLLECTION_OPS = ("add", "remove", "remove_at", "replace", "replace_all", "move", "clear")


def _lifecycle_step(rng: SplitMix64) -> dict[str, Any]:
    if rng.below(10) == 0:
        return {"op": "dispose"}
    step: dict[str, Any] = {"op": LIFECYCLE_OPS[rng.below(3)]}
    choice = rng.below(5)
    if choice == 0:
        step["hook"] = "throw"
    elif choice == 1:
        step["inner"] = INNER_OPS[rng.below(4)]
    return step


def _index(rng: SplitMix64, length: int) -> int:
    """Usually a valid index; sometimes one past the end, or any index of an empty list."""
    if length and rng.below(4) != 0:
        return rng.below(length)
    return length + rng.below(2)


def _collection_step(rng: SplitMix64, length: int) -> dict[str, Any]:
    op = COLLECTION_OPS[rng.below(len(COLLECTION_OPS))]
    if op == "add":
        return {"op": op, "item": ITEMS[rng.below(4)]}
    if op == "remove":
        return {"op": op, "item": ITEMS[rng.below(4)]}
    if op == "remove_at":
        return {"op": op, "index": _index(rng, length)}
    if op == "replace":
        return {"op": op, "index": _index(rng, length), "item": ITEMS[rng.below(4)]}
    if op == "replace_all":
        return {"op": op, "items": [ITEMS[rng.below(4)] for _ in range(rng.below(5))]}
    if op == "move":
        return {"op": op, "from": _index(rng, length), "to": _index(rng, length)}
    return {"op": "clear"}


def _collection_steps(rng: SplitMix64, count: int) -> list[dict[str, Any]]:
    steps: list[dict[str, Any]] = []
    items: list[str] = []
    for _ in range(count):
        step = _collection_step(rng, len(items))
        steps.append(step)
        _, items = collection_apply(items, step)
    return steps


def generate(domain: str, seed: int, count: int, max_steps: int) -> dict[str, Any]:
    """Return ``{"format": 1, "traces": [...]}``.

    Trace ``n`` uses ``SplitMix64(seed * 1_000_003 + n)``.
    """
    if domain not in ("lifecycle", "collection"):
        raise ValueError(f"unknown domain {domain!r}")
    traces: list[dict[str, Any]] = []
    for n in range(count):
        rng = SplitMix64(seed * 1_000_003 + n)
        length = 1 + rng.below(max_steps)
        if domain == "lifecycle":
            steps = [_lifecycle_step(rng) for _ in range(length)]
        else:
            steps = _collection_steps(rng, length)
        traces.append(
            {"id": f"{domain}-{seed}-{n}", "domain": domain, "seed": seed, "steps": steps}
        )
    return {"format": 1, "traces": traces}
