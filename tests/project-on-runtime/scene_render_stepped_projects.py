# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The stand-in scene drawn by Scene Render on an unpaced stepped clock, its camera standing still
until the run sets `INPUT_VALUES_STARTING_THE_CAMERA`, then moving through its time samples one time
code a picture, every picture from there on hashed.

Scene Render draws the scene's surfaces matte until it has built their shader, at a step that
depends on the machine. Standing still and with nothing it blends from frame to frame on, it draws
one picture before that and one after, and holds nothing of either once those parts are turned on.

The camera moves rather than a Model's object: each step opens every node at once, so whether a
continuous Model or Scene Render takes the value its upstream wrote in the same step or the one
before is a race, and a moving input lands a step early or late from run to run. The camera's time
samples move with the pictures Scene Render publishes, which a race never shifts.
"""

from scene_render_stepped_probes import HashesEachPicture
from scene_render_stepped_stand_in_scene import STAND_IN_SCENE_ASSET
from tatolab.scene import Scene, SceneRender
from project_clock_of_a_suite_comp import runs_on_the_project_clock, stepped_project_clock
from tatolab.sdk import Asset, CompBuilder, graph_generator

#: A step of project time, the pace Scene and Scene Render each draw at.
STEP_NS = 16_000_000
PICTURE_WIDTH = 320
PICTURE_HEIGHT = 180

#: The inputs a run sets, all of them for one frame, once Scene Render draws every surface through
#: its shader: the camera plays from its first time sample, and each part that blends the frames
#: before into a picture starts with that frame.
INPUT_VALUES_STARTING_THE_CAMERA = [
    ("scene_render", "play_camera_time_samples", True),
    ("scene_render", "anti_aliasing", True),
    ("scene_render", "reflections", True),
    ("scene_render", "bounced_light", True),
]


@runs_on_the_project_clock(stepped_project_clock(step_ns=STEP_NS))
@graph_generator
def the_stand_in_scene_drawn_on_a_stepped_clock(comp_builder: CompBuilder) -> None:
    """The stand-in scene into Scene Render, each of `INPUT_VALUES_STARTING_THE_CAMERA` off until
    the run sets it, into the node that hashes its pictures, on an unpaced stepped clock."""
    scene = comp_builder.add(Scene, name="scene", input_values={"scene": Asset(STAND_IN_SCENE_ASSET)})
    scene_render = comp_builder.add(
        SceneRender,
        name="scene_render",
        input_values={
            "width": PICTURE_WIDTH,
            "height": PICTURE_HEIGHT,
            **{name: False for _, name, _ in INPUT_VALUES_STARTING_THE_CAMERA},
        },
    )
    hasher = comp_builder.add(HashesEachPicture, name="hasher")
    comp_builder.connect(scene.output("stage"), scene_render.input("scene"))
    comp_builder.connect(scene_render.output("render"), hasher.input("picture"))
