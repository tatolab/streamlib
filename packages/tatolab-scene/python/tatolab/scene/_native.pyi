# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The native half of `tatolab-scene`, as the wheel's Python sees it.

Hand-written and gated against the compiled module by stubtest. The engine
never calls anything here.
"""

from os import PathLike
from typing import final

# pyo3 builds this from what the module registers, so the stub carries it too.
__all__ = ["SceneStage"]

@final
class SceneStage:
    """One Scene node's stage, opened from a scene file under its override layer."""

    def __new__(
        cls,
        source: str | PathLike[str],
        overrides_usda: str,
        scratch_folder: str | PathLike[str],
    ) -> SceneStage:
        """Open the scene file at `source` under the override layer `overrides_usda`, writing what the
        stage reads from into `scratch_folder`. Raises `ValueError` saying why a file cannot open."""

    def prims(self) -> list[tuple[str, str]]:
        """Every prim as `(path, type_name)`, parents before their children."""

    def set_translate(self, prim_path: str, translate: tuple[float, float, float]) -> None:
        """Move the prim at `prim_path` to `(x, y, z)`, authored in the override layer."""

    def translate_of(self, prim_path: str) -> tuple[float, float, float] | None:
        """The translate the prim at `prim_path` composes to, or `None`."""

    def overrides_usda(self) -> str:
        """The override layer as USDA text: every edit, and nothing of the scene file."""
