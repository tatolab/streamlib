# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A 3D scene for Tatolab streams: `Scene`, one USD stage held in the runtime.

A `Scene` opens a .usd, .usda, .usdc or .usdz file from the project's assets as a USD stage, and
a .gltf or .glb file into the same kind of stage. Every edit lives in the stage's override layer,
which the node holds as USDA text in its `overrides` input: it is saved with the project and
changed like any other input, and the scene file itself is never written. The stage is this
wheel's Rust; what lives here is the port surface and the log lines.
"""

from __future__ import annotations

import shutil
import tempfile
from pathlib import Path
from typing import Annotated, Callable, NamedTuple

from tatolab.stream import (
    Asset,
    AssetMedia,
    Description,
    Input,
    OutputPin,
    RuntimeContextLimitedAccess,
    log,
    node,
)

from . import _native

__all__ = ["Scene"]

#: How often a `Scene` looks at its inputs: to open a newly chosen file or override layer, and
#: to try again a file it could not open. It sends nothing between, as its output keeps its prims.
SCENE_INTERVAL_BETWEEN_LOOKS_MS = 200


class _OpenedFrom(NamedTuple):
    """What a stage was opened from: the asset and the override layer's text."""

    scene: Asset
    overrides: str


def lines_of_the_prims(stage: _native.SceneStage) -> "list[str]":
    """Each prim of `stage` as `<path> <type>`, parents before their children, with the
    translate it composes to when it has one."""
    lines = []
    for path, type_name in stage.prims():
        line = f"{path} {type_name or 'typeless'}"
        translate = stage.translate_of(path)
        if translate is not None:
            line += " translate=({:g}, {:g}, {:g})".format(*translate)
        lines.append(line)
    return lines


@node.meta(
    category="Sources",
    description=(
        "Open a 3D scene from the project's assets as a USD stage. Pick a .usd, .usda, .usdc, "
        ".usdz, .gltf or .glb file you imported in its `scene` input.\n\n"
        "Edits live in the stage's override layer, held as USDA text in `overrides` and saved "
        "with the project, so the scene file itself is never rewritten. `prims` hands on each "
        "prim of the composed stage, and each opening logs them."
    ),
)
@node(execution="continuous", interval_ms=SCENE_INTERVAL_BETWEEN_LOOKS_MS)
def Scene(
    *,
    scene: Input[Annotated[Asset, AssetMedia("scene")] | None] = Input(None),
    overrides: Input[
        Annotated[
            str,
            Description(
                "The stage's override layer as USDA text: every edit made to the scene, "
                "stronger than the file. Empty holds no edits."
            ),
        ]
    ] = Input(""),
    prims: OutputPin[
        Annotated[
            list[str],
            Description(
                "Each prim of the stage as its path and type, parents before their children, "
                "with the translate it composes to when it has one"
            ),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Opens the scene its `scene` names under the override layer its `overrides` holds, again
    whenever either changes, and hands on the stage's prims.

    While no scene is chosen, or the one chosen cannot be opened, the node reports itself not
    ready, saying why, and tries again at each look until it opens.
    """
    opened_from: "_OpenedFrom | None" = None
    scratch_folder: "Path | None" = None

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal opened_from, scratch_folder
        chosen = scene.get()
        if chosen is None:
            opened_from = None
            ctx.report_not_ready(
                "Scene names no scene file. To fix: set its `scene` input to a .usd, .usda, "
                ".usdc, .usdz, .gltf or .glb file imported into the project"
            )
            return
        wanted = _OpenedFrom(chosen, overrides.get())
        if wanted == opened_from:
            return
        # A stage reads its layers from files, so each opening gets a folder of its own and
        # the one before it goes once the new stage holds what it read.
        next_scratch_folder = Path(tempfile.mkdtemp(prefix="tatolab-scene-"))
        try:
            source = ctx.asset_content_path(chosen.asset, chosen.from_project)
            stage = _native.SceneStage(source, wanted.overrides, next_scratch_folder)
            lines = lines_of_the_prims(stage)
        except (ValueError, LookupError) as failure:
            shutil.rmtree(next_scratch_folder, ignore_errors=True)
            ctx.report_not_ready(f"Scene cannot open its scene file: {failure}")
            return
        if scratch_folder is not None:
            shutil.rmtree(scratch_folder, ignore_errors=True)
        scratch_folder = next_scratch_folder
        log.info(f"Scene opened {Path(source).name} with {len(lines)} prims:\n" + "\n".join(lines))
        prims.write(lines)
        ctx.report_ready()
        opened_from = wanted

    return each_frame
