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
        self._prims_of_the_lights: "list[PrimOfANode]" = []
        #: The prim of each material nodes handed on, by the material's name.
        self.prims_of_the_materials: "dict[str, str]" = {}

    @property
    def prims_of_the_nodes(self) -> "list[PrimOfANode]":
        """What each node down the scene wire added to this stage or drives of it: the objects
        and parts in the order the chain added them, then the lights."""
        return [*self._prims_of_the_objects, *self._prims_of_the_lights]

    def values_alone_changed_by(self, state: SceneState) -> "list[tuple[str, str]] | None":
        """Each driven `(prim, attribute)` `state` sets to another value, where that is all it
        changes of the state the stage follows; `None` where it changes anything else, which
        only a drawing of the whole stage takes up."""
        held_beside = (self.state.source, self.state.overrides, self.state.added, self.state.lights, self.state.materials)
        if (state.source, state.overrides, state.added, state.lights, state.materials) != held_beside:
            return None
        held = {(prim, attribute): value for prim, attribute, value in self.state.driven}
        wanted = {(prim, attribute): value for prim, attribute, value in state.driven}
        if held.keys() != wanted.keys():
            return None
        return sorted(driven for driven, value in wanted.items() if held[driven] != value)

    def follow(self, state: SceneState) -> None:
        """Make the open stage what `state` says: its override layer replaced and each attribute
        driven, or let go of, as `state` drives it. Raises `ValueError` for an override layer
        that does not open, keeping the one it had.

        A new override layer lets go of every driven value first, so each is driven again over
        what the new layer holds, as the Scene node drives it over a stage it opens again."""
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
        wanted = {(prim, attribute): value for prim, attribute, value in state.driven}
        if state.overrides != self.state.overrides:
            self.stage.replace_overrides(state.overrides)
            let_go = [(prim, attribute) for prim, attribute, _ in self.state.driven]
        else:
            let_go = [
                (prim, attribute)
                for prim, attribute, _ in self.state.driven
                if (prim, attribute) not in wanted
            ]
        for prim, attribute in let_go:
            self.stage.stop_driving(prim, attribute)
        driven: "list[tuple[str, str, float | tuple[float, ...]]]" = []
        for (prim, attribute), value in wanted.items():
            try:
                self.stage.drive(prim, attribute, value)
            except ValueError:
                # The Scene node warns about an attribute no number drives.
                continue
            driven.append((prim, attribute, value))
        self.state = SceneState(
            state.source, state.overrides, tuple(driven), state.added, lights=state.lights, materials=state.materials
        )
