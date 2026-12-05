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

    def translate_of(self, prim_path: str) -> tuple[float, float, float] | None:
        """The composed value of the prim at `prim_path`'s `xformOp:translate`, or `None`."""

    def set_translate(self, prim_path: str, translate: tuple[float, float, float]) -> None:
        """Author `translate` as the prim at `prim_path`'s `xformOp:translate` in the override
        layer. Raises `ValueError` for a prim the stage does not hold."""

    def drive(self, prim_path: str, attribute: str, value: float) -> None:
        """Drive the prim at `prim_path`'s `attribute` to `value` in the wired layer, which is never
        saved. Raises `ValueError` for a prim the stage does not hold or an attribute of a type
        no number drives."""

    def stop_driving(self, prim_path: str, attribute: str) -> None:
        """Stop driving the prim at `prim_path`'s `attribute`, so it takes its own value again."""

    def driven_value_of(
        self, prim_path: str, attribute: str
    ) -> float | tuple[float, float, float] | None:
        """The composed value of the prim at `prim_path`'s `attribute` as a wire drives it: a
        number, `(r, g, b)`-like for a three-component attribute, or `None`."""

    def overrides_usda(self) -> str:
        """The override layer, every edit made to the stage, as USDA text."""
