"""ScoredFilteredCompositeVM — score-ranked visible projection."""

from __future__ import annotations

from collections.abc import Callable
from typing import TypeVar

from vmx._reactive import native as _native
from vmx.components.base import _ComponentVMBase
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.filtered_composite_vm import FilteredCompositeVM, FilteredCursorPolicy

VM = TypeVar("VM", bound=_ComponentVMBase)


class ScoredFilteredCompositeVM(FilteredCompositeVM[VM]):
    """Filters out ``None`` scores and orders remaining items by descending score."""

    def __init__(
        self,
        source: CompositeVM[VM],
        *,
        scorer: Callable[[VM], float | int | None],
        cursor_policy: FilteredCursorPolicy = FilteredCursorPolicy.SNAP_TO_FIRST,
    ) -> None:
        self._scorer = scorer
        super().__init__(
            source,
            predicate=lambda vm: scorer(vm) is not None,
            cursor_policy=cursor_policy,
        )

    def _ordered_visible(self) -> list[VM]:
        scored: list[tuple[int, float | int, VM]] = []
        for index, item in enumerate(self._source):
            score = self._scorer(item)
            if score is not None:
                scored.append((index, score, item))
        if self._key is None:
            scored.sort(key=lambda entry: (-entry[1], entry[0]))
        else:
            # Descending score, then the comparer, then source order. Both sorts
            # are stable: the comparer sort keeps source order for equal items,
            # and the score sort keeps the comparer order within equal scores.
            key = self._key
            scored.sort(key=lambda entry: key(entry[2]), reverse=self._reverse)
            scored.sort(key=lambda entry: -entry[1])
        return [item for _, _, item in scored]

    def refresh_scores(self) -> None:
        if _native.active:
            _native.mutate("refresh_scores()", self._recompute)
            return
        self._recompute()
