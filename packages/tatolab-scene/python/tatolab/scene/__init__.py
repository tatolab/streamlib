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
import weakref
from pathlib import Path
from typing import Annotated, Callable, NamedTuple

from tatolab.stream import (
    Asset,
    AssetMedia,
    Description,
    Input,
    NodeContentsRow,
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


class _OpenedScene:
    """A stage and the scratch folder it reads its layers from, removed once the stage is
    dropped: when a newer opening replaces it, or when the node stops and lets go of it."""

    def __init__(self, source: str, overrides: str) -> None:
        folder = tempfile.mkdtemp(prefix="tatolab-scene-")
        self._remove_the_folder = weakref.finalize(self, shutil.rmtree, folder, True)
        try:
            self.stage = _native.SceneStage(source, overrides, folder)
        except BaseException:
            self._remove_the_folder()
            raise


def rows_of_the_prims(stage: _native.SceneStage) -> "list[NodeContentsRow]":
    """Each prim of `stage` as a row of the node's contents, parents before their children,
    with the translate it composes to when it has one."""
    rows: "list[NodeContentsRow]" = []
    for path, type_name in stage.prims():
        row: NodeContentsRow = {"path": path, "kind": type_name}
        translate = stage.translate_of(path)
        if translate is not None:
            row["properties"] = {"translate": list(translate)}
        rows.append(row)
    return rows


def line_of_the_prim(row: NodeContentsRow) -> str:
    """A prim's row as `<path> <type>`, with ` translate=(x, y, z)` when it has one."""
    line = f"{row['path']} {row['kind'] or 'typeless'}"
    translate = row.get("properties", {}).get("translate")
    if translate is not None:
        line += " translate=({:g}, {:g}, {:g})".format(*translate)
    return line


@node.meta(
    category="Sources",
    description=(
        "Open a 3D scene from the project's assets as a USD stage. Pick a .usd, .usda, .usdc, "
        ".usdz, .gltf or .glb file you imported in its `scene` input.\n\n"
        "Edits live in the stage's override layer, held as USDA text in `overrides` and saved "
        "with the project, so the scene file itself is never rewritten. `prims` hands on each "
        "prim of the composed stage, the node shows them as its contents, and each opening logs "
        "them."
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

    Each opening reports the stage's prims as the node's contents, so a client lists them on
    the node. While no scene is chosen, or the one chosen cannot be opened, the node reports
    itself not ready, saying why, holds no contents, and tries again at each look until it opens.
    """
    opened_from: "_OpenedFrom | None" = None
    # Held only so its scratch folder lasts until a newer opening replaces it.
    opened: "_OpenedScene | None" = None

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal opened_from, opened
        chosen = scene.get()
        if chosen is None:
            if opened is not None:
                ctx.report_contents(None)
            opened_from, opened = None, None
            ctx.report_not_ready(
                "Scene names no scene file. To fix: set its `scene` input to a .usd, .usda, "
                ".usdc, .usdz, .gltf or .glb file imported into the project"
            )
            return
        wanted = _OpenedFrom(chosen, overrides.get())
        if wanted == opened_from:
            return
        try:
            source = ctx.asset_content_path(chosen.asset, chosen.from_project)
            opening = _OpenedScene(source, wanted.overrides)
            rows = rows_of_the_prims(opening.stage)
        except (ValueError, LookupError) as failure:
            if opened is not None:
                ctx.report_contents(None)
            # Forgotten, so going back to the inputs it last opened with opens them again.
            opened_from, opened = None, None
            ctx.report_not_ready(f"Scene cannot open: {failure}")
            return
        opened, opened_from = opening, wanted
        lines = [line_of_the_prim(row) for row in rows]
        log.info(f"Scene opened {Path(source).name} with {len(lines)} prims:\n" + "\n".join(lines))
        prims.write(lines)
        ctx.report_contents(rows)
        ctx.report_ready()

    return each_frame
