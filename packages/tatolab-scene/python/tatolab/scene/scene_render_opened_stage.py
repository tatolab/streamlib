# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The stage a Scene Render opens from the `SceneState` a Scene node sends, and follows as that
state changes."""

from __future__ import annotations

import shutil
import tempfile
import weakref
from dataclasses import replace
from typing import Any, Literal, TypedDict

from . import _native
from .scene_state import SceneState


#: The transform operation that places a node's object.
PLACE_OF_AN_OBJECT = "xformOp:transform"


class PrimOfANode(TypedDict):
    """A prim of the open stage a node down the scene wire added, or the part it drives."""

    path: str
    node: str
    is_its: Literal["object", "copies", "part", "light"]


class OpenedStage:
    """A stage the node opened from a `SceneState`, and the scratch folder it reads its layers
    from, removed once the stage is dropped."""

    def __init__(self, state: SceneState) -> None:
        folder = tempfile.mkdtemp(prefix="tatolab-scene-render-")
        self._remove_the_folder = weakref.finalize(self, shutil.rmtree, folder, True)
        try:
            self.stage = _native.SceneStage(state.source, state.overrides, folder)
        except BaseException:
            self._remove_the_folder()
            raise
        self.state = SceneState(state.source, state.overrides)
        # The box a stage without a camera is framed around: its first drawing's, kept while
        # the stage is open so a moved prim shows moved instead of the camera following it.
        self.framed: Any = None
        self._prims_of_the_objects: "list[PrimOfANode]" = []
        # Each attribute driven on the stage, by its prim's path, with its value.
        self._driven: "dict[tuple[str, str], float | tuple[float, ...]]" = {}
        self._prims_of_the_lights: "list[PrimOfANode]" = []
        #: The prim of each material nodes handed on, by the material's name.
        self.prims_of_the_materials: "dict[str, str]" = {}

    @property
    def prims_of_the_nodes(self) -> "list[PrimOfANode]":
        """What each node down the scene wire added to this stage or drives of it: the objects
        and parts in the order the chain added them, then the lights."""
        return [*self._prims_of_the_objects, *self._prims_of_the_lights]

    def values_alone_changed_by(self, state: SceneState) -> "list[tuple[str, str]] | None":
        """Each `(prim, attribute)` `state` sets to another value, the place of an object among
        them, where that is all it changes of the state the stage follows; `None` where it
        changes anything else, which only a drawing of the whole stage takes up."""
        held = self.state
        if (state.source, state.overrides, state.lights, state.materials) != (
            held.source, held.overrides, held.lights, held.materials
        ) or len(state.added) != len(held.added):
            return None
        changed: "list[tuple[str, str]]" = []
        for was, now, prim in zip(held.added, state.added, self._prims_of_the_objects):
            if replace(now, placement=was.placement, drives=was.drives) != was:
                return None
            if now.placement != was.placement:
                if (now.placement is None) != (was.placement is None):
                    return None
                changed.append((prim["path"], PLACE_OF_AN_OBJECT))
            before = {(under, attribute): value for under, attribute, value in was.drives}
            after = {(under, attribute): value for under, attribute, value in now.drives}
            if before.keys() != after.keys():
                return None
            changed += [(prim["path"] + under, attribute) for (under, attribute), value in after.items() if before[(under, attribute)] != value]
        return sorted(changed)

    def follow(self, state: SceneState) -> None:
        """Make the open stage what `state` says: its override layer replaced, and each object,
        light and material the nodes added, and each attribute they drive, as `state` has it.
        Raises `ValueError` for an override layer that does not open, keeping the one it had.

        A new override layer lets go of every driven value first, so each is driven again over
        what the new layer holds."""
        drawn_with = self.prims_of_the_materials
        if state.materials != self.state.materials:
            paths = self.stage.replace_added_materials(state.materials)
            self.prims_of_the_materials = {
                material.name: path for material, path in zip(state.materials, paths)
            }
            self.state = replace(self.state, materials=state.materials)
        if state.added != self.state.added or self.prims_of_the_materials != drawn_with:
            paths = iter(
                self.stage.replace_added(
                    [
                        (
                            object_.name, object_.shape, object_.placement, object_.visible, object_.part,
                            object_.instanced, self.prims_of_the_materials.get(object_.material or ""),
                        )
                        for object_ in state.added
                    ]
                )
            )
            self._prims_of_the_objects = [
                {"path": object_.part, "node": object_.name, "is_its": "part"}
                if object_.part is not None
                else {"path": next(paths), "node": object_.name, "is_its": "copies" if object_.instanced else "object"}
                for object_ in state.added
            ]
            self.state = replace(self.state, added=state.added)
        if state.lights != self.state.lights:
            paths = self.stage.replace_added_lights(state.lights)
            self._prims_of_the_lights = [
                {"path": path, "node": light.name, "is_its": "light"} for path, light in zip(paths, state.lights)
            ]
            self.state = replace(self.state, lights=state.lights)
        wanted = {
            (prim["path"] + under, attribute): value
            for object_, prim in zip(state.added, self._prims_of_the_objects)
            for under, attribute, value in object_.drives
        }
        if state.overrides != self.state.overrides:
            self.stage.replace_overrides(state.overrides)
            let_go = list(self._driven)
        else:
            let_go = [driven for driven in self._driven if driven not in wanted]
        for driven in let_go:
            self.stage.stop_driving(*driven)
            del self._driven[driven]
        for driven, value in wanted.items():
            if self._driven.get(driven) == value:
                continue
            try:
                self.stage.drive(*driven, value)
            except ValueError:
                # The Model node says which of its names drives nothing.
                self._driven.pop(driven, None)
                continue
            self._driven[driven] = value
        self.state = SceneState(
            state.source, state.overrides, state.added, lights=state.lights, materials=state.materials
        )
