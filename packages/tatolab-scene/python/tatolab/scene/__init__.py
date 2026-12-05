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

#: How long after answering its last edit a `Scene` keeps the stage that edit changed while its
#: `overrides` input has not yet caught up, waiting for the runtime to set what it answered. The
#: runtime sets an answer as soon as it lands, so this only bounds a set that never comes, as
#: for an answer given too late, or an undo of the edit that landed before the node looked: past
#: it, the stage reopens from the inputs as they are.
SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S = 2.0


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
    # While the value sets of edits made on the open stage are on their way, the `overrides`
    # texts the input passes through to catch up with the stage, oldest first: the text from
    # before the first edit, then each answered. The input showing any of them at or after the
    # last it showed is still catching up; any other text is a change from elsewhere.
    overrides_on_their_way: "list[str]" = []
    # Until when the input is given to catch up, from the last edit answered.
    on_their_way_until = 0.0
    editor_named = False
    # The context of the last look, which an edit finding the stage behind the inputs opens
    # them through.
    context_of_the_last_look: "RuntimeContextLimitedAccess | None" = None

    def open_from(ctx: RuntimeContextLimitedAccess, wanted: _OpenedFrom) -> "tuple[_OpenedScene, list[NodeContentsRow], str]":
        """The stage `wanted` opens to, its prims' rows and the scene file's path; raises
        `ValueError` or `LookupError` saying why it cannot open."""
        source = ctx.asset_content_path(wanted.scene.asset, wanted.scene.from_project)
        opening = _OpenedScene(source, wanted.overrides)
        return opening, rows_of_the_prims(opening.stage), source

    def edit_the_contents(edit: "dict[str, Any]") -> "dict[str, Any]":
        nonlocal opened, opened_from, edited_since_the_prims_were_handed_on, on_their_way_until
        path, translate = the_translate_an_edit_moves_a_prim_to(edit)
        chosen = scene.get()
        if chosen is None or context_of_the_last_look is None:
            raise ValueError("Scene has no scene open, so it moves no prim")
        # Every value set made before this edit has reached the inputs, so a stage that is not
        # what they say holds a change it must not keep: an edit whose transaction was refused,
        # or one whose value set never came, or it misses one made elsewhere. It opens again.
        wanted = _OpenedFrom(chosen, overrides.get())
        editing = opened
        if editing is None or wanted != opened_from:
            editing, _, _ = open_from(context_of_the_last_look, wanted)
            opened = editing
            overrides_on_their_way.clear()
        editing.stage.set_translate(path, translate)
        overrides_after_the_edit = editing.stage.overrides_usda()
        # The stage already holds the edit, so the value set it comes back as opens nothing
        # again, nor does any text the input passes through on its way there.
        if not overrides_on_their_way:
            overrides_on_their_way.append(wanted.overrides)
        overrides_on_their_way.append(overrides_after_the_edit)
        on_their_way_until = time.monotonic() + SCENE_WAITS_FOR_AN_EDIT_TO_REACH_ITS_INPUT_S
        opened_from = wanted._replace(overrides=overrides_after_the_edit)
        edited_since_the_prims_were_handed_on = True
        return {"overrides": overrides_after_the_edit}

    def still_catching_up_with_the_stage(wanted: _OpenedFrom) -> bool:
        """Whether `wanted` is the inputs on their way to the open stage's edits, dropping
        the texts it has passed; once caught up, given up on, or changed from elsewhere, none
        is on its way any more."""
        if opened_from is None or wanted.scene != opened_from.scene:
            overrides_on_their_way.clear()
            return False
        if wanted.overrides in overrides_on_their_way and time.monotonic() < on_their_way_until:
            del overrides_on_their_way[: overrides_on_their_way.index(wanted.overrides)]
            if len(overrides_on_their_way) > 1:
                return True
        overrides_on_their_way.clear()
        return False

    def hand_on_the_prims(ctx: RuntimeContextLimitedAccess, rows: "list[NodeContentsRow]") -> "list[str]":
        lines = [line_of_the_prim(row) for row in rows]
        prims.write(lines)
        ctx.report_contents(rows)
        return lines

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal opened_from, opened, edited_since_the_prims_were_handed_on, editor_named
        nonlocal context_of_the_last_look
        context_of_the_last_look = ctx
        if not editor_named:
            ctx.edit_contents_with(edit_the_contents)
            editor_named = True
        chosen = scene.get()
        if chosen is None:
            if opened is not None:
                ctx.report_contents(None)
            opened_from, opened = None, None
            overrides_on_their_way.clear()
            ctx.report_not_ready(
                "Scene names no scene file. To fix: set its `scene` input to a .usd, .usda, "
                ".usdc, .usdz, .gltf or .glb file imported into the project"
            )
            return
        wanted = _OpenedFrom(chosen, overrides.get())
        if (
            overrides_on_their_way
            and opened_from is not None
            and still_catching_up_with_the_stage(wanted)
        ):
            # The stage holds edits whose value sets are on their way; its prims are handed on
            # once they land, so an edit whose transaction is refused is never shown.
            return
        if wanted == opened_from:
            if edited_since_the_prims_were_handed_on and opened is not None:
                hand_on_the_prims(ctx, rows_of_the_prims(opened.stage))
                edited_since_the_prims_were_handed_on = False
            return
        try:
            opening, rows, source = open_from(ctx, wanted)
        except (ValueError, LookupError) as failure:
            if opened is not None:
                ctx.report_contents(None)
            # Forgotten, so going back to the inputs it last opened with opens them again.
            opened_from, opened = None, None
            overrides_on_their_way.clear()
            ctx.report_not_ready(f"Scene cannot open: {failure}")
            return
        opened, opened_from = opening, wanted
        edited_since_the_prims_were_handed_on = False
        overrides_on_their_way.clear()
        lines = hand_on_the_prims(ctx, rows)
        log.info(f"Scene opened {Path(source).name} with {len(lines)} prims:\n" + "\n".join(lines))
        ctx.report_ready()

    return each_frame
