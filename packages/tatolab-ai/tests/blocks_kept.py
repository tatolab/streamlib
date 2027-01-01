# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Keeps the blocks a test's own process times, as a recording would."""

from __future__ import annotations

import contextlib
from collections.abc import Iterator


class BlocksKept:
    """The names of the blocks this process timed, in the order they finished."""

    def __init__(self) -> None:
        self.finished: list[tuple[str, bool]] = []

    @contextlib.contextmanager
    def timed_block(self, name: str) -> Iterator[None]:
        raised = True
        try:
            yield
            raised = False
        finally:
            self.finished.append((name, raised))

    def report_a_value(self, name: object, value: float) -> None: ...

    def take_each_once(self) -> list[tuple[str, bool]]:
        each_once = list(dict.fromkeys(self.finished))
        self.finished.clear()
        return each_once
