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
PLACE_OF_AN_OBJECT = "xformOp:transform:placement"
#: The one that places a part of the scene a node drives.
PLACE_OF_A_PART = "xformOp:transform"
#: The attribute that places a light or a camera a node added.
PLACE_OF_A_LIGHT_OR_CAMERA = "xformOp:transform"

#: The attribute each value of a light a node added is named as changed by. Any of them has the
#: stage read the whole light again, so `width` stands for the radius of a round one too.
ATTRIBUTE_OF_A_LIGHT = {
    "placement": PLACE_OF_A_LIGHT_OR_CAMERA,
    "visible": "visibility",
    "color": "inputs:color",
    "intensity": "inputs:intensity",
    "width": "inputs:width",
    "height": "inputs:height",
    "angle": "inputs:angle",
    "cone_angle": "inputs:shaping:cone:angle",
    "cone_softness": "inputs:shaping:cone:softness",
    "casts_shadow": "inputs:shadow:enable",
    "shadow_softness": "inputs:shadow:softness",
}

#: The prim every other of a stage is under, which the scene file's own animation plays from.
THE_WHOLE_SCENE = "/"


class PrimOfANode(TypedDict):
    """A prim of the open stage a node down the scene wire added, or the part it drives."""

    path: str
    #: The name the node runs under, and its UUID, the `id` a graph names it by.
    node: str
    node_id: str
    is_its: Literal["object", "copies", "part", "light", "camera"]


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
        # What the stage's added layer was last written from: each object as it takes it.
        self._objects_added: "list[tuple[Any, ...]]" = []
        # The same less the parts that are only placed and where each of the others is.
        self._objects_but_where_they_are: "list[tuple[Any, ...]]" = []
        # What plays: the second each file's animation is at, by the prim it plays under, and the
        # attributes wires drove over it.
        self._playing: "dict[str, float]" = {}
        self._driven_over_what_plays: "set[tuple[str, str]]" = set()
        # The parts nodes placed over their own animation as it began to play.
        self._placed_as_it_began_to_play: "set[str | None]" = set()
        # Each attribute driven on the stage, by its prim's path, with its value.
        self._driven: "dict[tuple[str, str], float | tuple[float, ...]]" = {}
        self._prims_of_the_lights: "list[PrimOfANode]" = []
        self._prims_of_the_cameras: "list[PrimOfANode]" = []
        #: The prim of each material nodes handed on, by the material's name.
        self.prims_of_the_materials: "dict[str, str]" = {}
        #: The materials the drawing drawn tells apart from those like them, each fed a live picture.
        self.pictured: "list[str]" = []

    @property
    def prims_of_the_nodes(self) -> "list[PrimOfANode]":
        """What each node down the scene wire added to this stage or drives of it: the objects
        and parts in the order the chain added them, then the lights and the cameras."""
        return [*self._prims_of_the_objects, *self._prims_of_the_lights, *self._prims_of_the_cameras]

    def values_alone_changed_by(self, state: SceneState) -> "list[tuple[str, str]] | None":
        """Each `(prim, attribute)` `state` sets to another value, where that is all it changes of the
        state the stage follows; `None` where it changes anything else, which only a drawing of the
        whole stage takes up.

        Among them are the place of an object, a camera or a part nodes start or stop placing, what
        a Light node sets of its light, what a file's animation moves, and what the override layer
        places, hides or shows."""
        held = self.state
        were = [(each, prim) for each, prim in zip(held.added, self._prims_of_the_objects) if not each.is_a_part_only_placed]
        are = [each for each in state.added if not each.is_a_part_only_placed]
        if (state.source, state.materials) != (held.source, held.materials) or (
            len(are), len(state.cameras), len(state.lights)
        ) != (len(were), len(held.cameras), len(held.lights)):
            return None
        changed: "set[tuple[str, str]]" = set()
        placed_before = {each.part: each.placement for each in held.added if each.is_a_part_only_placed}
        placed_now = {each.part: each.placement for each in state.added if each.is_a_part_only_placed}
        if (placed_before.keys() ^ placed_now.keys()) & {each.part for each in are}:
            return None
        # Of two nodes that place one part the later does.
        for added in (held.added, state.added):
            placing = [each.part for each in added if each.part is not None and each.placement is not None]
            if len(set(placing)) != len(placing):
                return None
        came_or_went: "list[str]" = []
        for part in placed_before.keys() | placed_now.keys():
            before_it_moved, moved_to = placed_before.get(part), placed_now.get(part)
            if part is not None and moved_to != before_it_moved:
                changed.add((part, PLACE_OF_A_PART))
                if moved_to is None or before_it_moved is None:
                    came_or_went.append(part)
                    changed.add((part, "xformOpOrder"))
        times = [(THE_WHOLE_SCENE, held.animated_at, state.animated_at)]
        for (was, prim), now in zip(were, are):
            if replace(now, placement=was.placement, drives=was.drives, animated_at=was.animated_at) != was:
                return None
            times.append((prim["path"], was.animated_at, now.animated_at))
            if now.placement != was.placement:
                if (now.placement is None) != (was.placement is None):
                    return None
                changed.add((prim["path"], PLACE_OF_AN_OBJECT if now.part is None else PLACE_OF_A_PART))
            before = {(under, attribute): value for under, attribute, value in was.drives}
            after = {(under, attribute): value for under, attribute, value in now.drives}
            if before.keys() != after.keys():
                return None
            changed |= {
                (prim["path"] + under, attribute)
                for (under, attribute), value in after.items()
                if before[(under, attribute)] != value
            }
        for camera_was, camera_now, prim in zip(held.cameras, state.cameras, self._prims_of_the_cameras):
            if camera_now == camera_was:
                continue
            if replace(camera_now, placement=camera_was.placement) != camera_was or camera_was.placement is None or camera_now.placement is None:
                return None
            changed.add((prim["path"], PLACE_OF_A_LIGHT_OR_CAMERA))
        for light_was, light_now, prim in zip(held.lights, state.lights, self._prims_of_the_lights):
            if light_now == light_was:
                continue
            before_it_changed = {field: getattr(light_was, field) for field in ATTRIBUTE_OF_A_LIGHT}
            if replace(light_now, node=light_was.node, **before_it_changed) != light_was:
                return None
            changed.update(
                (prim["path"], ATTRIBUTE_OF_A_LIGHT[field])
                for field, value in before_it_changed.items()
                if getattr(light_now, field) != value
            )
        for under, before_it, now_it in times:
            if (before_it is None) != (now_it is None):
                return None
            if before_it != now_it:
                changed.update(self.stage.attributes_played_under(under))
        if state.overrides != held.overrides:
            moved = self.stage.prims_alone_moved_by_overrides(state.overrides)
            if moved is None:
                return None
            changed.update(moved)
        if any(self._moves_others_too(part) for part in came_or_went):
            return None
        return sorted(changed)

    def _moves_others_too(self, part: str) -> bool:
        try:
            return self.stage.is_composed_by_others(part)
        except ValueError:
            return True  # No object of the scene, which following the state says.

    def moves_cameras_alone(self, changed: "list[tuple[str, str]] | None") -> bool:
        """Whether the attributes `changed`, as `values_alone_changed_by` lists them, only place
        cameras nodes added, which moves no object and no light."""
        placing_a_camera = {(prim["path"], PLACE_OF_A_LIGHT_OR_CAMERA) for prim in self._prims_of_the_cameras}
        return bool(changed) and placing_a_camera.issuperset(changed or ())

    def follow(self, state: SceneState) -> None:
        """Make the open stage what `state` says: its override layer replaced, and each object,
        light, camera and material the nodes added, and each attribute they drive, as `state` has it.
        Each file's animation is played to where `state` has it.
        Raises `ValueError` for an override layer that does not open, keeping the one it had.

        A new override layer that does more than move prims no wire drives lets go of every driven
        value first, so each is driven again over what the new layer holds."""
        if state.materials != self.state.materials:
            paths = self.stage.replace_added_materials(state.materials)
            self.prims_of_the_materials = {
                material.name: path for material, path in zip(state.materials, paths)
            }
            self.state = replace(self.state, materials=state.materials)
        objects = [
            (
                object_.name, object_.shape, object_.placement, object_.visible, object_.part,
                object_.instanced, self.prims_of_the_materials.get(object_.material or ""),
            )
            for object_ in state.added
        ]
        if objects != self._objects_added:
            but_where_they_are = [
                (*each[:2], *each[3:]) for each, object_ in zip(objects, state.added) if not object_.is_a_part_only_placed
            ]
            # What an animation moves is found again where one placed by a node as it was is let go of.
            let_go_of = self._placed_as_it_began_to_play - {each.part for each in state.added}
            # A file that animates a part's own matrix holds it over the node's until it is found again.
            placed = {(each.part, PLACE_OF_A_PART) for each in state.added} - {
                (each.part, PLACE_OF_A_PART) for each in self.state.added
            }
            let_go_of = let_go_of or placed.intersection(self.stage.attributes_played_under(THE_WHOLE_SCENE))
            if let_go_of or but_where_they_are != self._objects_but_where_they_are:
                self._stop_playing()
            paths = iter(self.stage.replace_added(objects))
            self._objects_added, self._objects_but_where_they_are = objects, but_where_they_are
            self._prims_of_the_objects = [
                {"path": object_.part, "node": object_.name, "node_id": object_.node, "is_its": "part"}
                if object_.part is not None
                else {"path": next(paths), "node": object_.name, "node_id": object_.node, "is_its": "copies" if object_.instanced else "object"}
                for object_ in state.added
            ]
            self.state = replace(self.state, added=state.added)
        # A node replaced by another of its name brings the same objects under its own UUID.
        for object_, prim in zip(state.added, self._prims_of_the_objects):
            prim["node_id"] = object_.node
        if state.lights != self.state.lights:
            paths = self.stage.replace_added_lights(state.lights)
            self._prims_of_the_lights = [
                {"path": path, "node": light.name, "node_id": light.node, "is_its": "light"}
                for path, light in zip(paths, state.lights)
            ]
            self.state = replace(self.state, lights=state.lights)
        if state.cameras != self.state.cameras:
            paths = self.stage.replace_added_cameras(state.cameras)
            self._prims_of_the_cameras = [
                {"path": path, "node": camera.name, "node_id": camera.node, "is_its": "camera"}
                for path, camera in zip(paths, state.cameras)
            ]
            self.state = replace(self.state, cameras=state.cameras)
        wanted = {
            (prim["path"] + under, attribute): value
            for object_, prim in zip(state.added, self._prims_of_the_objects)
            for under, attribute, value in object_.drives
        }
        if state.overrides != self.state.overrides and not self.stage.move_by_overrides(state.overrides):
            # Read again from its file, as an edit may hide what it animates or show it.
            self._stop_playing()
            self.stage.replace_overrides(state.overrides)
            let_go = list(self._driven)
        else:
            let_go = [driven for driven in self._driven if driven not in wanted]
        for driven in let_go:
            self.stage.stop_driving(*driven)
            del self._driven[driven]
        self._play(state, set(wanted), let_go)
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
            state.source, state.overrides, state.added, lights=state.lights, cameras=state.cameras,
            materials=state.materials, animated_at=state.animated_at,
        )

    def _play(self, state: SceneState, driven: "set[tuple[str, str]]", let_go: "list[tuple[str, str]]") -> None:
        """Play each file's animation to where `state` has it, leaving what `driven` names to the
        wires that drive it, and taking up again what they `let_go` of."""
        objects = [
            (prim["path"], object_)
            for object_, prim in zip(state.added, self._prims_of_the_objects)
            if object_.part is None
        ]
        times = [(THE_WHOLE_SCENE, state.animated_at), *((path, object_.animated_at) for path, object_ in objects)]
        playing = {under: seconds for under, seconds in times if seconds is not None}
        if not self._playing.keys() <= playing.keys():
            self._stop_playing()
        if playing.keys() - self._playing.keys():
            self._placed_as_it_began_to_play |= {each.part for each in state.added if each.is_a_part_only_placed}
        for under, seconds in playing.items():
            if self._playing.get(under) == seconds and not let_go and driven == self._driven_over_what_plays:
                continue
            added = [path for path, _ in objects] if under == THE_WHOLE_SCENE else []
            self.stage.play(under, added, sorted(driven), seconds)
        self._playing, self._driven_over_what_plays = playing, driven

    def _stop_playing(self) -> None:
        if self._playing:
            self.stage.stop_playing()
            self._playing = {}
            self._placed_as_it_began_to_play = set()
