# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The native half of `tatolab-scene`, as the wheel's Python sees it.

Hand-written and gated against the compiled module by stubtest. The engine
never calls anything here.
"""

from os import PathLike
from typing import ClassVar, final

# pyo3 builds this from what the module registers, so the stub carries it too.
__all__ = ["DrawingTextures", "SceneStage"]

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

    def replace_overrides(self, overrides_usda: str) -> None:
        """Replace the override layer with `overrides_usda` without reading the scene file again.
        Raises `ValueError` for a broken layer, and the stage keeps the one it had."""

    def drawing_textures(self) -> DrawingTextures:
        """What a renderer draws of the stage, laid out as the textures the Scene Render node's
        shaders read. Raises `ValueError` for a scene with more to draw than those textures hold."""

@final
class DrawingTextures:
    """A stage's drawing as the textures the Scene Render node's shaders read: the corners, the
    records and the atlas."""

    DATA_TEXTURE_WIDTH: ClassVar[int]
    """How many texels wide the corners and records textures are."""
    TEXELS_PER_CORNER: ClassVar[int]
    TEXELS_PER_MESH: ClassVar[int]
    TEXELS_PER_MATERIAL_INPUT: ClassVar[int]
    TEXELS_PER_MATERIAL: ClassVar[int]
    TEXELS_PER_LIGHT: ClassVar[int]
    LONGEST_DATA_TEXTURE: ClassVar[int]
    """The most rows a float texture may have, which every GPU the runtime draws on takes."""

    @property
    def corners(self) -> bytes:
        """The corners texture's texels, four little-endian floats each, row by row."""
    @property
    def corner_rows(self) -> int: ...
    @property
    def corner_count(self) -> int:
        """How many corners there are to draw, three to a triangle."""
    @property
    def records(self) -> bytes:
        """The records texture's texels, four little-endian floats each, row by row."""
    @property
    def record_rows(self) -> int: ...
    @property
    def first_material_texel(self) -> int: ...
    @property
    def first_light_texel(self) -> int: ...
    @property
    def light_count(self) -> int: ...
    @property
    def atlas(self) -> bytes:
        """The atlas's RGBA pixels, eight bits a channel, row by row from the top."""
    @property
    def atlas_width(self) -> int: ...
    @property
    def atlas_height(self) -> int: ...
    @property
    def atlas_generation(self) -> int:
        """A number no other atlas has, the same as the drawing before's when this drawing kept
        its atlas, so a reader that uploaded that one need not upload it again."""
    @property
    def z_up(self) -> bool:
        """Whether the stage's up axis is Z rather than Y."""
    @property
    def unreadable_textures(self) -> list[str]:
        """Every texture a material reads that could not be read or decoded."""
    @property
    def bounds(
        self,
    ) -> tuple[tuple[float, float, float], tuple[float, float, float]] | None:
        """The box the stage's meshes fill, as `(lowest, highest)`, or `None` for a stage with
        nothing to draw."""
    def view(
        self,
        width: int,
        height: int,
        framed: tuple[tuple[float, float, float], tuple[float, float, float]] | None = None,
    ) -> tuple[
        list[float], tuple[float, float, float], tuple[float, float, float], float, float, bool
    ]:
        """What a picture `width` by `height` pixels looks through, as `(clip_columns, eye,
        forward, near, far, orthographic)`: the sixteen numbers of the four columns that take a
        point to Vulkan's clip space, where the camera is, which way it looks, the depths it
        draws between and whether it is orthographic. A stage without a camera is framed around
        `framed`, a `bounds` of an earlier drawing, or around its own bounds without one."""
