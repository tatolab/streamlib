# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A World node moves the objects its Body nodes name by physics and by the project's rules, the
same way at any frame rate, starts over exactly, and says what it cannot do."""

from __future__ import annotations

import os
import random
from dataclasses import replace
from pathlib import Path

import pytest
from tatolab.scene import SceneState
from tatolab.scene.scene_state import AddedObject

from tatolab.world import BodyState
from world_stand_ins import FLOOR, SECOND, RunningWorld, a_box, a_scene_file, placed

CRATE = BodyState("/World/Crate")

RULES_THAT_COUNT_HITS_AND_PUSH = """
def start(world):
    world.state["chance"] = world.random.random()

def step(world):
    crate = world.bodies["Crate"]
    if world.action("shove").pressed:
        crate.push((3.0 + world.state["chance"], 0.0, 0.0))
    if world.action("lift").held:
        crate.push((0.0, 12.0 * world.dt, 0.0))
    for hit in world.hits:
        world.score += hit.impulse
"""


def test_a_crate_falls_onto_the_floor_and_the_hit_is_sent_on_as_hard_as_it_was(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (1.0, 3.0, 2.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, replace(CRATE, mass=2.0))

    assert placed(world.look(0), "/World/Crate") == pytest.approx((1.0, 3.0, 2.0))
    assert placed(world.run(3, 60), "/World/Crate") == pytest.approx((1.0, 0.5, 2.0), abs=0.01)

    assert world.ctx.not_ready is None
    assert world.outputs["hit"].writes == [True]
    assert world.outputs["hit_strength"].writes == [pytest.approx(2.0 * (2 * 9.81 * 2.5) ** 0.5, rel=0.1)]
    fell_for = (2 * 2.5 / 9.81) ** 0.5
    assert world.outputs["hit"].stamps == [pytest.approx(fell_for * SECOND, abs=SECOND / 60)]


def test_an_object_keeps_its_own_size_and_only_those_the_world_moves_are_placed(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 1.0, 0.0), (0.5, 2.0, 1.0)))
    moved = RunningWorld(tmp_path, scene, FLOOR, CRATE).run(1, 30)

    assert [each.part for each in moved.added] == ["/World/Crate"]
    assert moved.added[0].placement == pytest.approx(
        (0.25, 0, 0, 0, 0, 1.0, 0, 1.0, 0, 0, 0.5, 0, 0, 0, 0, 1), abs=0.01
    )


def the_end_of_a_game(folder: Path, frames_per_second: int) -> "tuple[SceneState, float]":
    scene = a_scene_file(
        folder, a_box("Crate", (0.0, 0.6, 0.0)), *(a_box(f"Pile{each}", (1.5, 0.5 + each, 0.0)) for each in range(4))
    )
    world = RunningWorld(
        folder, scene, FLOOR, CRATE, *(BodyState(f"/World/Pile{each}") for each in range(4)),
        rules=RULES_THAT_COUNT_HITS_AND_PUSH, actions=("shove", "lift"),
    )
    presses = [
        (SECOND // 7, world.action("shove").pressed), (SECOND // 3, world.action("lift").pressed),
        (SECOND // 2 + 5, world.action("lift").released), (SECOND + 11, world.action("shove").pressed),
    ]
    for frame in range(3 * frames_per_second + 1):
        now_ns = frame * SECOND // frames_per_second
        while presses and presses[0][0] <= now_ns:
            at_ns, pin = presses.pop(0)
            pin.fires_at(at_ns)
        world.look(now_ns)
    assert world.ctx.not_ready is None
    return world.outputs["stage"].writes[-1], world.score


def test_the_same_presses_end_in_the_same_crash_at_any_frame_rate(tmp_path: Path):
    at_60 = the_end_of_a_game(tmp_path, 60)
    assert at_60[1] > 0.0
    assert the_end_of_a_game(tmp_path, 30) == at_60
    assert the_end_of_a_game(tmp_path, 24) == at_60


def test_a_reset_starts_the_world_over_exactly(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 2.0, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE, rules=RULES_THAT_COUNT_HITS_AND_PUSH, actions=("shove",))
    world.action("shove").pressed.fires_at(SECOND // 2)
    first = world.run(2, 60), world.score, world.step

    world.reset.fires_at(3 * SECOND)
    world.action("shove").pressed.fires_at(3 * SECOND + SECOND // 2)
    again = world.run(2, 60, start_ns=3 * SECOND), world.score, world.step

    assert again == first
    assert world.step == 240


def test_two_players_press_one_action_each_for_their_own_body(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Car1", (0.0, 0.5, 0.0)), a_box("Car2", (0.0, 0.5, 5.0)))
    world = RunningWorld(
        tmp_path, scene, FLOOR, BodyState("/World/Car1", friction=0.0), BodyState("/World/Car2", friction=0.0),
        actions=("go",),
        rules="""
def step(world):
    for player in (1, 2):
        if world.action("go", player).pressed:
            world.bodies[f"Car{player}"].velocity = (3.0, 0.0, 0.0)
""",
    )
    world.action("go", player=2).pressed.fires_at(0)
    moved = world.run(1, 60)
    assert placed(moved, "/World/Car1")[0] == pytest.approx(0.0, abs=1e-3)
    assert placed(moved, "/World/Car2")[0] > 1.0


def test_worlds_side_by_side_keep_their_own_time_bodies_and_score(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)), a_box("Ball", (5.0, 3.0, 0.0)))
    rules = "def step(world):\n    world.score += 1\n"
    first = RunningWorld(tmp_path, scene, FLOOR, CRATE, rules=rules)
    paused = RunningWorld(tmp_path, scene, FLOOR, BodyState("/World/Ball"), rules=rules, speed=0.0)
    paused.ctx.node_name = "Other"
    both = scene
    for frame in range(61):
        # The second world takes the scene the first one moved.
        paused.scene.arrived.append(first.look(frame * SECOND // 60))
        both = paused.look(frame * SECOND // 60)
    assert (first.score, paused.score) == (120.0, 0.0)
    assert placed(both, "/World/Crate")[1] < 1.0
    assert placed(both, "/World/Ball")[1] == pytest.approx(3.0)


def test_an_object_a_node_adds_is_moved_where_it_is_added(tmp_path: Path):
    shape = tmp_path / "shape"
    shape.mkdir()
    (shape / "car.usda").write_text('#usda 1.0\n(\n    defaultPrim = "Car"\n)\ndef Xform "Car"\n{\n' + a_box("Hull", (0.0, 1.0, 0.0)) + "}\n")
    turned_about_y = (0.0, 0.0, 1.0, 10.0, 0.0, 1.0, 0.0, 4.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0)
    car = AddedObject("Car", str(shape / "car.usda"), turned_about_y, node="a-model")
    scene = replace(a_scene_file(tmp_path), added=(car,))
    world = RunningWorld(tmp_path, scene, FLOOR, BodyState("/Added/Car"))

    assert world.look(0).added[0].placement == pytest.approx(turned_about_y, abs=1e-5)
    moved = world.run(2, 60)
    assert [replace(each, placement=None) for each in moved.added] == [replace(car, placement=None)]
    resting = (*turned_about_y[:7], -0.5, *turned_about_y[8:])
    assert moved.added[0].placement == pytest.approx(resting, abs=0.01)


def test_each_object_drawn_under_a_path_is_a_body_and_a_sent_body_reads_back(tmp_path: Path):
    crates_drawn = (a_box(f"Crate{each}", (3.0 * each, 1.0, 0.0)) for each in range(3))
    scene = a_scene_file(tmp_path, *crates_drawn, '    def Material "Paint"\n    {\n    }\n')
    crates = BodyState("/World/*", "rules", "capsule", (1.0, 2.0, 1.0), 3.0, 0.25, 0.5)
    assert BodyState.from_bytes(crates.to_bytes()) == crates
    moved = RunningWorld(tmp_path, scene, crates).look(0)
    assert [each.part for each in moved.added] == ["/World/Crate0", "/World/Crate1", "/World/Crate2", "/World/Floor"]


def test_a_change_to_the_rules_takes_effect_as_the_world_runs_and_a_broken_one_is_said(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 0.5, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE, rules="def step(world):\n    world.score += 1\n")
    world.run(1, 60)
    assert world.score == 120.0

    def written(text: str, at: int) -> None:
        world.rules_file.write_text(text)
        os.utime(world.rules_file, ns=(at, at))

    written("def step(world):\n    world.score = world.bodies['Lost'].position[0]\n", 1)
    world.look(SECOND + SECOND // 50)
    assert world.ctx.not_ready is not None
    assert "rules.py, line 2" in world.ctx.not_ready and "Crate" in world.ctx.not_ready
    assert world.step == 122

    written("def step(world:\n", 2)
    world.look(SECOND + SECOND // 40)
    assert world.ctx.not_ready is not None and "rules.py, line 1: SyntaxError" in world.ctx.not_ready

    written("def step(world):\n    world.score += 2\n", 3)
    world.look(SECOND + SECOND // 20)
    assert world.ctx.not_ready is None
    assert world.score == 126.0


def test_the_rules_go_back_to_a_save_exactly(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)))
    world = RunningWorld(
        tmp_path, scene, FLOOR, CRATE,
        rules="""
import math
def step(world):
    world.state.setdefault("seen", []).append((world.step, world.bodies["Crate"].position, world.random.random()))
    if world.step == 30 and "saved" not in KEPT:
        KEPT["saved"] = world.save()
    if len(world.state["seen"]) == 90 and "first" not in KEPT:
        KEPT["first"] = world.state["seen"]
        world.restore(KEPT["saved"])
    elif len(world.state["seen"]) == 90:
        world.score = 1.0 if world.state["seen"][31:] == KEPT["first"][31:] else -1.0
KEPT = {}
""",
    )
    world.run(2, 60)
    assert world.ctx.not_ready is None
    assert world.score == 1.0


def test_what_cannot_be_a_body_is_said_and_the_rest_goes_on(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE, BodyState("/World/Lost"), replace(CRATE, object="/World"))
    world.run(1, 30)
    assert world.ctx.not_ready is not None and "/World/Lost" in world.ctx.not_ready
    world.pins["bodies"].value = world.pins["bodies"].value[:2]
    fallen = world.run(2, 30, start_ns=2 * SECOND)
    assert world.ctx.not_ready is None
    assert placed(fallen, "/World/Crate")[1] == pytest.approx(0.5, abs=0.01)


def test_moving_the_camera_or_an_upstream_object_does_not_start_the_world_over(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)), a_box("Sign", (9.0, 1.0, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE)
    spot, moved = None, scene
    for frame in range(31):
        spot = (1.0, 0.0, 0.0, random.random(), 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)
        world.scene.arrived.append(replace(scene, added=(AddedObject("Sign", "", spot, part="/World/Sign"),)))
        moved = world.look(frame * SECOND // 30)
    assert world.step == 120
    assert moved.added[0].placement == spot


def test_a_reset_starts_from_where_an_upstream_object_stands_now(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE)
    world.run(1, 30)
    higher = (0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 7.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 1.0)
    world.scene.arrived.append(replace(scene, added=(AddedObject("Crate", "", higher, part="/World/Crate"),)))
    world.look(2 * SECOND)
    world.reset.fires_at(3 * SECOND)
    assert placed(world.look(3 * SECOND), "/World/Crate") == pytest.approx((0.0, 7.0, 0.0))


def test_a_reset_gives_the_rules_back_their_own_globals_and_starts_at_its_own_time(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 90.0, 0.0)))
    rules = """
steps = 0
def step(world):
    global steps
    steps += 1
    world.score = steps + 1000 * world.action("go").pressed
"""
    ends = []
    for frames_per_second in (24, 30, 60):
        world = RunningWorld(tmp_path, scene, FLOOR, CRATE, rules=rules, actions=("go",))
        fired, moved = False, scene
        for frame in range(2 * frames_per_second + 1):
            now_ns = frame * SECOND // frames_per_second
            if now_ns >= SECOND + 2_000 and not fired:
                fired = True
                world.reset.fires_at(SECOND + 1_000)
                world.action("go").pressed.fires_at(SECOND + 2_000)
            moved = world.look(now_ns)
        ends.append((placed(moved, "/World/Crate"), world.step, world.score))
        assert max(world.outputs["score"].writes) >= 120
    assert ends[0][1] == 119
    assert ends[0][2] == 119.0
    assert ends[1:] == ends[:1] * 2


def test_rules_that_arrive_or_are_mended_as_the_world_runs_start_it_over(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 0.5, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE)
    world.run(1, 60)
    world.rules_file.write_text("def start(world):\n    world.state['fuel'] = missing\n")
    world.pins["rules"].value = "rules.py"
    world.look(SECOND + 1)
    assert world.ctx.not_ready is not None and "rules.py, line 2: NameError" in world.ctx.not_ready
    world.rules_file.write_text(
        "def start(world):\n    world.state['fuel'] = 7\n\ndef step(world):\n    world.score = world.state['fuel']\n"
    )
    world.look(2 * SECOND)
    assert (world.ctx.not_ready, world.step) == (None, 0)
    world.look(3 * SECOND)
    assert (world.score, world.step) == (7.0, 120)


@pytest.mark.parametrize("mistake", ["world.score = None", "raise SystemExit(1)", "world.bodies['Floor'].push((1, 0, 0))"])
def test_a_mistake_in_the_rules_is_said_with_its_line_and_the_world_goes_on(tmp_path: Path, mistake: str):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE, rules=f"def step(world):\n    {mistake}\n")
    fallen = world.run(2, 30)
    assert world.ctx.not_ready is not None and "rules.py, line 2" in world.ctx.not_ready
    assert placed(fallen, "/World/Crate")[1] == pytest.approx(0.5, abs=0.01)


def test_a_save_holds_the_hits_and_the_bodies_the_state_names(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 1.0, 0.0)))
    world = RunningWorld(
        tmp_path, scene, FLOOR, CRATE,
        rules="""
saved = None
def step(world):
    global saved
    if world.hits and saved is None:
        world.state["target"] = world.hits[0].other_than("Floor")
        saved = world.save()
        world.restore(saved)
        world.score = len(world.hits) + (world.state["target"] is world.bodies["Crate"])
""",
    )
    world.run(1, 60)
    assert (world.ctx.not_ready, world.score) == (None, 2.0)


def test_a_body_takes_up_another_feel_and_an_unrelated_edit_without_starting_over(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)), a_box("Sign", (9.0, 1.0, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE, BodyState("/World/Sign", moved_by="nothing"))

    def with_the_sign_at(x: float, overrides: str = "") -> SceneState:
        spot = (0.5, 0.0, 0.0, x, 0.0, 0.5, 0.0, 1.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 1.0)
        return replace(scene, overrides=overrides, added=(AddedObject("Sign", "", spot, part="/World/Sign"),))

    world.scene.arrived[:] = [with_the_sign_at(9.0)]
    world.run(1, 60)
    world.pins["bodies"].value = tuple(
        replace(each, body=replace(each.body, friction=0.1)) for each in world.pins["bodies"].value
    )
    world.scene.arrived.append(with_the_sign_at(12.0, '#usda 1.0\nover "World"\n{\n    custom int note = 1\n}\n'))
    world.look(2 * SECOND)
    assert (world.ctx.not_ready, world.step) == (None, 240)


def test_a_scene_that_stops_opening_leaves_the_world_running_as_it_was(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE)
    world.run(1, 60)
    whole = Path(scene.source).read_text()
    Path(scene.source).write_text(whole[: len(whole) // 2])
    os.utime(scene.source, ns=(1, 1))
    world.look(2 * SECOND)
    assert world.ctx.not_ready is not None and "does not open" in world.ctx.not_ready
    Path(scene.source).write_text(whole)
    world.look(3 * SECOND)
    assert (world.ctx.not_ready, world.step) == (None, 360)


def test_a_world_turned_off_hands_the_scene_on_as_it_came_and_starts_over_as_it_is_turned_on(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE, running=False)
    world.look(0)
    world.look(SECOND)
    assert world.outputs["stage"].writes == [scene]
    assert world.ctx.not_ready is None
    assert list(world.outputs["motion"].writes[-1].bodies) == ["/World/Crate"]

    world.pins["running"].value = True
    assert placed(world.look(2 * SECOND), "/World/Crate") == pytest.approx((0.0, 3.0, 0.0))
    assert placed(world.look(3 * SECOND), "/World/Crate")[1] < 1.0

    world.pins["running"].value = False
    assert world.look(4 * SECOND) == scene
    assert world.step == 0


def test_a_world_places_its_bodies_and_leaves_them_hidden_or_shown(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)))
    (crate,) = RunningWorld(tmp_path, scene, FLOOR, CRATE).look(0).added
    assert crate.is_a_part_only_placed


def test_a_scene_that_draws_nothing_yet_goes_on_and_starts_no_rules(tmp_path: Path):
    nothing_yet = SceneState("")
    world = RunningWorld(tmp_path, nothing_yet, FLOOR, CRATE, rules=RULES_THAT_COUNT_HITS_AND_PUSH)
    assert world.look(0) == nothing_yet
    assert world.ctx.not_ready == "World waits for a scene that draws something"

    world.scene.arrived.append(a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0))))
    world.look(SECOND)
    assert world.ctx.not_ready is None
    assert world.step == 0


def test_a_reset_made_while_the_scene_is_empty_starts_the_world_over_once_it_is_back(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Crate", (0.0, 3.0, 0.0)))
    world = RunningWorld(tmp_path, scene, FLOOR, CRATE)
    world.run(2, 30)
    world.scene.arrived.append(SceneState(""))
    world.reset.fires_at(3 * SECOND)
    world.look(3 * SECOND)
    world.scene.arrived.append(scene)
    assert placed(world.look(4 * SECOND), "/World/Crate") == pytest.approx((0.0, 3.0, 0.0))
    assert world.step == 0


def test_a_reset_measures_a_body_again_whose_part_was_moved(tmp_path: Path):
    lid = a_box("Lid", (0.0, 0.5, 0.0))
    stack = f"""
    def Xform "Stack"
    {{
        double3 xformOp:translate = (0, 5, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
{a_box("Base", (0.0, -0.5, 0.0))}{lid}    }}
"""
    bare = a_scene_file(tmp_path, stack)

    def with_the_lid_at(height: float) -> SceneState:
        at = (0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, height, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 1.0)
        return replace(bare, added=(AddedObject("Lid", "", at, part="/World/Stack/Lid"),))

    world = RunningWorld(tmp_path, with_the_lid_at(0.5), FLOOR, BodyState("/World/Stack"))
    assert placed(world.run(3, 30), "/World/Stack")[1] == pytest.approx(1.0, abs=0.02)

    world.scene.arrived.append(with_the_lid_at(-2.5))
    world.reset.fires_at(4 * SECOND)
    assert placed(world.run(3, 30, 4 * SECOND), "/World/Stack")[1] == pytest.approx(3.0, abs=0.02)
