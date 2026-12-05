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
import time
import weakref
from pathlib import Path
from numbers import Real
from typing import Annotated, Any, Callable, NamedTuple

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

#: How long a `Scene` keeps a stage an edit changed while its `overrides` input still holds the
#: text from before the edit, waiting for the runtime to set the text the edit answered. Longer
#: than the runtime waits on the edit's answer, so a set still on its way is never raced; a set
#: that never comes reopens the stage from the inputs as they are.
SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S = 10.0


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


def the_translate_an_edit_moves_a_prim_to(edit: "dict[str, Any]") -> "tuple[str, tuple[float, float, float]]":
    """The prim an edit of a Scene's contents moves and where to, from
    `{"path": "/World/Chair", "properties": {"translate": [x, y, z]}}`; raises `ValueError` for
    an edit of any other shape."""
    path = edit.get("path")
    properties = edit.get("properties")
    translate = properties.get("translate") if isinstance(properties, dict) else None
    if (
        not isinstance(path, str)
        or not isinstance(properties, dict)
        or set(properties) != {"translate"}
        or not isinstance(translate, list)
        or len(translate) != 3
        or not all(isinstance(axis, Real) and not isinstance(axis, bool) for axis in translate)
    ):
        raise ValueError(
            "Scene edits the translate of one prim. To fix: send "
            '{"path": "/World/Chair", "properties": {"translate": [x, y, z]}}'
        )
    x, y, z = (float(axis) for axis in translate)
    return path, (x, y, z)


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
        "them. Moving a prim through the runtime's `edit_node_contents` writes its translate "
        "into `overrides`."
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
    the node, and a client's edit of a prim's translate is made on the open stage and answered
    as the new `overrides`, which the runtime sets as the client's value set. While no scene is chosen, or the one chosen cannot be opened, the node reports
    itself not ready, saying why, holds no contents, and tries again at each look until it opens.
    """
    opened_from: "_OpenedFrom | None" = None
    # The open stage, and its scratch folder until a newer opening replaces it.
    opened: "_OpenedScene | None" = None
    # Whether an edit changed the open stage since its prims were last handed on.
    edited_since_the_prims_were_handed_on = False
    # The inputs the open stage was opened or last edited from, and until when they stand for
    # the stage while the value set of its last edit is on its way.
    standing_in_until_the_edit_arrives: "tuple[_OpenedFrom, float] | None" = None
    editor_named = False

    def edit_the_contents(edit: "dict[str, Any]") -> "dict[str, Any]":
        nonlocal opened_from, edited_since_the_prims_were_handed_on
        nonlocal standing_in_until_the_edit_arrives
        path, translate = the_translate_an_edit_moves_a_prim_to(edit)
        if opened is None or opened_from is None:
            raise ValueError("Scene has no scene open, so it moves no prim")
        opened.stage.set_translate(path, translate)
        overrides_after_the_edit = opened.stage.overrides_usda()
        # The stage already holds the edit, so the value set it comes back as opens nothing
        # again; until it arrives, the inputs from before the edit stand for the stage.
        if standing_in_until_the_edit_arrives is None:
            standing_in_until_the_edit_arrives = (opened_from, 0.0)
        standing_in_until_the_edit_arrives = (
            standing_in_until_the_edit_arrives[0],
            time.monotonic() + SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S,
        )
        opened_from = opened_from._replace(overrides=overrides_after_the_edit)
        edited_since_the_prims_were_handed_on = True
        return {"overrides": overrides_after_the_edit}

    def hand_on_the_prims(ctx: RuntimeContextLimitedAccess, rows: "list[NodeContentsRow]") -> "list[str]":
        lines = [line_of_the_prim(row) for row in rows]
        prims.write(lines)
        ctx.report_contents(rows)
        return lines

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal opened_from, opened, edited_since_the_prims_were_handed_on, editor_named
        nonlocal standing_in_until_the_edit_arrives
        if not editor_named:
            ctx.edit_contents_with(edit_the_contents)
            editor_named = True
        chosen = scene.get()
        if chosen is None:
            if opened is not None:
                ctx.report_contents(None)
            opened_from, opened, standing_in_until_the_edit_arrives = None, None, None
            ctx.report_not_ready(
                "Scene names no scene file. To fix: set its `scene` input to a .usd, .usda, "
                ".usdc, .usdz, .gltf or .glb file imported into the project"
            )
            return
        wanted = _OpenedFrom(chosen, overrides.get())
        if standing_in_until_the_edit_arrives is not None:
            stands_in, until = standing_in_until_the_edit_arrives
            if wanted == opened_from or time.monotonic() >= until:
                standing_in_until_the_edit_arrives = None
            elif wanted == stands_in:
                wanted = opened_from
        if wanted == opened_from:
            if edited_since_the_prims_were_handed_on and opened is not None:
                hand_on_the_prims(ctx, rows_of_the_prims(opened.stage))
                edited_since_the_prims_were_handed_on = False
            return
        try:
            source = ctx.asset_content_path(chosen.asset, chosen.from_project)
            opening = _OpenedScene(source, wanted.overrides)
            rows = rows_of_the_prims(opening.stage)
        except (ValueError, LookupError) as failure:
            if opened is not None:
                ctx.report_contents(None)
            # Forgotten, so going back to the inputs it last opened with opens them again.
            opened_from, opened, standing_in_until_the_edit_arrives = None, None, None
            ctx.report_not_ready(f"Scene cannot open: {failure}")
            return
        opened, opened_from = opening, wanted
        edited_since_the_prims_were_handed_on = False
        standing_in_until_the_edit_arrives = None
        lines = hand_on_the_prims(ctx, rows)
        log.info(f"Scene opened {Path(source).name} with {len(lines)} prims:\n" + "\n".join(lines))
        ctx.report_ready()

    return each_frame
