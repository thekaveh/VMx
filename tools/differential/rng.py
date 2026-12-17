"""SplitMix64: a seeded generator whose output is the same on every Python version."""

from __future__ import annotations

MASK = (1 << 64) - 1


class SplitMix64:
    """Deterministic 64-bit generator. ``below`` uses ``next() % n``."""

    def __init__(self, seed: int) -> None:
        self._state = seed & MASK

    def next(self) -> int:
        self._state = (self._state + 0x9E3779B97F4A7C15) & MASK
        z = self._state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
        return z ^ (z >> 31)

    def below(self, n: int) -> int:
        return self.next() % n
