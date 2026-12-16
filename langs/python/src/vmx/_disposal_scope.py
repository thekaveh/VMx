from __future__ import annotations

from types import TracebackType

from typing_extensions import Self


class _DisposalScope:
    """Context-manager protocol: leaving the block disposes the object (ADR-0346)."""

    def dispose(self) -> None:  # implemented by the subclass
        raise NotImplementedError

    def __enter__(self) -> Self:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self.dispose()
