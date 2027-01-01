# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Two worlds of one comp over the stand-in scene: a steady one whose Box jumps every second, and
one whose rules take far longer than a tick, moving the scene the first passes on."""

from pathlib import Path

from scene_render_stepped_stand_in_scene import STAND_IN_SCENE_ASSET
from tatolab.scene import Scene
from tatolab.sdk import Asset, CompBuilder, graph_generator
from tatolab.world import Body, World
from world_probes import WatchesTwoWorlds

STEADY_RULES_FILE_NAME = "steady_rules.py"
STALLING_RULES_FILE_NAME = "stalling_rules.py"

STEADY_RULES = """
def step(world):
    if world.step % 120 == 0:
        world.bodies["Box"].velocity = (0.0, 2.0, 0.0)
    world.score += len(world.hits)
"""

#: How long each step of the stalling world takes, several ticks of the project.
SECONDS_A_STALLING_STEP_TAKES = 0.25

STALLING_RULES = f"""
import time

def step(world):
    until = time.monotonic() + {SECONDS_A_STALLING_STEP_TAKES}
    while time.monotonic() < until:
        pass
"""


def write_the_rules_of_the_worlds(project_directory: Path) -> None:
    (project_directory / STEADY_RULES_FILE_NAME).write_text(STEADY_RULES, encoding="utf-8")
    (project_directory / STALLING_RULES_FILE_NAME).write_text(STALLING_RULES, encoding="utf-8")


@graph_generator
def a_steady_world_beside_one_that_stalls(comp_builder: CompBuilder) -> None:
    """The stand-in scene into a World of its Floor and Box, into a World of its Pillar whose rules
    stall, both watched by one node."""
    scene = comp_builder.add(Scene, name="scene", input_values={"scene": Asset(STAND_IN_SCENE_ASSET)})
    floor = comp_builder.add(Body, name="floor", input_values={"object": "/World/Floor", "moved_by": "nothing"})
    box = comp_builder.add(Body, name="box", input_values={"object": "/World/Box"})
    pillar = comp_builder.add(Body, name="pillar", input_values={"object": "/World/Pillar", "moved_by": "rules"})
    steady = comp_builder.add(World, name="steady", input_values={"rules": STEADY_RULES_FILE_NAME})
    stalling = comp_builder.add(
        World, name="stalling",
        input_values={"rules": STALLING_RULES_FILE_NAME, "steps_per_second": 10},
    )
    watcher = comp_builder.add(WatchesTwoWorlds, name="watcher")
    comp_builder.connect(scene.output("stage"), steady.input("scene"))
    comp_builder.connect(floor.output("body"), steady.input("bodies.0.body"))
    comp_builder.connect(box.output("body"), steady.input("bodies.1.body"))
    comp_builder.connect(pillar.output("body"), stalling.input("bodies.0.body"))
    comp_builder.connect(steady.output("stage"), stalling.input("scene"))
    comp_builder.connect(stalling.output("stage"), watcher.input("stage"))
    comp_builder.connect(steady.output("hit"), watcher.input("hit"))
    comp_builder.connect(steady.output("step"), watcher.input("steady_step"))
    comp_builder.connect(steady.output("score"), watcher.input("score"))
    comp_builder.connect(stalling.output("step"), watcher.input("stalling_step"))
