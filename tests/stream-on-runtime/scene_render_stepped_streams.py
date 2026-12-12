# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The stand-in scene drawn by Scene Render on an unpaced stepped clock, its camera moving through
its time samples one time code a picture, every picture hashed.

The camera moves rather than a Model's object: each step opens every node at once, so whether a
continuous Model or Scene Render takes the value its upstream wrote in the same step or the one
before is a race, and a moving input lands a step early or late from run to run. The camera's time
samples move with the pictures Scene Render publishes, which a race never shifts.
"""

from scene_render_stepped_probes import HashesEachPicture
from scene_render_stepped_stand_in_scene import STAND_IN_SCENE_ASSET
from tatolab.scene import Scene, SceneRender
from tatolab.stream import Asset, SteppedStreamClock, StreamBuilder, graph_generator

#: A step of stream time, the pace Scene and Scene Render each draw at.
STEP_NS = 16_000_000
#: The steps the stream runs before its clock stops, past the pictures hashed.
STEPS = 120
PICTURE_WIDTH = 320
PICTURE_HEIGHT = 180


@graph_generator
def the_stand_in_scene_drawn_on_a_stepped_clock(stream_builder: StreamBuilder) -> None:
    """The stand-in scene into Scene Render playing its camera's time samples, every picture
    hashed, on an unpaced stepped clock."""
    stream_builder.run_on_clock(SteppedStreamClock(step_ns=STEP_NS, stop_after_steps=STEPS))
    scene = stream_builder.add(Scene, name="scene", input_values={"scene": Asset(STAND_IN_SCENE_ASSET)})
    scene_render = stream_builder.add(
        SceneRender,
        name="scene_render",
        input_values={
            "width": PICTURE_WIDTH,
            "height": PICTURE_HEIGHT,
            "play_camera_time_samples": True,
        },
    )
    hasher = stream_builder.add(HashesEachPicture, name="hasher")
    stream_builder.connect(scene.output("stage"), scene_render.input("scene"))
    stream_builder.connect(scene_render.output("render"), hasher.input("picture"))
