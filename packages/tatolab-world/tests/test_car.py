# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A World drives a car of the scene on its own wheels, the same way at any frame rate, says the
force it feels, and follows it with a camera."""

from __future__ import annotations

from dataclasses import replace
from pathlib import Path
from typing import Any

import numpy
import pytest
from tatolab.scene import SceneState
from tatolab.scene.scene_state import SoundPlayed

from tatolab.world import BodiesInMotion, BodyMotion, BodyState, ChaseCameraState
from tatolab.world.world import WiredBody, WiredCamera
from world_stand_ins import (
    FLOOR,
    SECOND,
    MessageInput,
    ProjectContext,
    RecordingOutputPin,
    RunningWorld,
    ValueInput,
    a_box,
    a_scene_file,
)

WHEEL_RADIUS = 0.35
CAR = BodyState("/World/Car", mass=1200.0, wheels="Wheel*")
WALL = BodyState("/World/Wall", moved_by="nothing")
CHASE = ChaseCameraState("main_chase", "the-uuid-of-chase", "Car", behind=6.0, above=2.0, looks_above=1.0)

RULES_TO_DRIVE = """
CARS = {1: "Car", 2: "Other"}

def step(world):
    for player, name in CARS.items():
        if name not in world.bodies:
            continue
        held = lambda action: world.action(action, player).held
        world.bodies[name].drive(
            force=8000.0 * (held("gas") - held("back")), steer=0.25 * held("right"), brake=9000.0 * held("brake")
        )
    for hit in world.hits:
        if hit.other_than("Car"):
            world.score += 1
"""


def a_car(name: str, x: float, z: float = 0.0) -> str:
    """A car facing -Z: a body over four wheels, made ten times too small under a transform that
    makes up for it."""
    wheels = "".join(
        a_box(f"Wheel{index}", (side * 0.08, 0.035, end * 0.13), (0.02, 2 * WHEEL_RADIUS / 10, 2 * WHEEL_RADIUS / 10))
        for index, (side, end) in enumerate(((-1, -1), (1, -1), (-1, 1), (1, 1)))
    )
    return f"""
    def Xform "{name}"
    {{
        double3 xformOp:translate = ({x}, 0, {z})
        float3 xformOp:scale = (10, 10, 10)
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:scale"]
{a_box("Body", (0.0, 0.08, 0.0), (0.18, 0.12, 0.46))}
{wheels}
    }}
"""


def transform_of(scene: SceneState, path: str) -> "numpy.ndarray":
    return numpy.array(next(each.placement for each in scene.added if each.part == path)).reshape(4, 4)


def drive(folder: Path, frames_per_second: int, seconds: int = 4) -> "tuple[RunningWorld, SceneState]":
    """Drive ahead into a wall, turning on the way."""
    scene = a_scene_file(folder, a_car("Car", 0.0), a_box("Wall", (0.0, 1.0, -18.0), (40.0, 2.0, 1.0)))
    world = RunningWorld(
        folder, scene, FLOOR, WALL, CAR, rules=RULES_TO_DRIVE, actions=("gas", "right"), cameras=(CHASE,)
    )
    return world, drive_on(world, frames_per_second, seconds)


def drive_on(world: RunningWorld, frames_per_second: int, seconds: int, start_ns: int = 0) -> SceneState:
    presses = [
        (start_ns + SECOND // 7, world.action("gas").pressed), (start_ns + SECOND, world.action("right").pressed),
        (start_ns + SECOND * 3 // 2 + 7, world.action("right").released),
        (start_ns + 3 * SECOND, world.action("gas").released),
    ]
    for frame in range(seconds * frames_per_second + 1):
        now_ns = start_ns + frame * SECOND // frames_per_second
        while presses and presses[0][0] <= now_ns:
            at_ns, pin = presses.pop(0)
            pin.fires_at(at_ns)
        world.look(now_ns)
    assert world.ctx.not_ready is None
    return world.outputs["stage"].writes[-1]


def test_the_same_presses_end_in_the_same_crash_at_any_frame_rate(tmp_path: Path):
    ends = []
    for frames_per_second in (24, 30, 60):
        folder = tmp_path / str(frames_per_second)
        folder.mkdir()
        world, end = drive(folder, frames_per_second)
        assert world.score >= 1.0
        ends.append((end.added, end.cameras, world.score))

    assert ends[0] == ends[1] == ends[2]


def test_a_reset_puts_the_car_its_wheels_and_its_camera_back_and_the_drive_is_the_same_again(tmp_path: Path):
    world, end = drive(tmp_path, 30)
    at_first = world.outputs["stage"].writes[0]

    world.reset.fires_at(10 * SECOND)
    assert world.look(10 * SECOND) == at_first
    assert drive_on(world, 30, 4, 10 * SECOND) == end


def test_the_wheels_stand_on_the_ground_under_the_car_and_roll_as_far_as_it_goes(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_car("Car", 3.0))
    world = RunningWorld(tmp_path, scene, FLOOR, CAR, rules=RULES_TO_DRIVE, actions=("gas",))
    at_rest = world.run(1, 60)
    world.action("gas").pressed.fires_at(SECOND)

    rolled, before = 0.0, None
    for frame in range(61, 121):
        drawn = world.look(frame * SECOND // 60)
        car = transform_of(drawn, "/World/Car")
        for index in range(4):
            wheel = car @ transform_of(drawn, f"/World/Car/Wheel{index}")
            assert wheel[1, 3] == pytest.approx(WHEEL_RADIUS, abs=0.03)
        along = (car @ transform_of(drawn, "/World/Car/Wheel0"))[1:3, 2]
        if before is not None:
            rolled += numpy.arcsin(
                (before[0] * along[1] - before[1] * along[0]) / numpy.linalg.norm(before) / numpy.linalg.norm(along)
            )
        before = along

    went = transform_of(at_rest, "/World/Car")[2, 3] - transform_of(drawn, "/World/Car")[2, 3]
    assert went > 2.0
    assert abs(rolled) * WHEEL_RADIUS == pytest.approx(went, rel=0.03)
    assert transform_of(at_rest, "/World/Car")[:3, 3] == pytest.approx((3.0, 0.0, 0.0), abs=0.02)


def test_two_players_drive_two_cars(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_car("Car", -4.0), a_car("Other", 4.0))
    world = RunningWorld(
        tmp_path, scene, FLOOR, CAR, replace(CAR, object="/World/Other"), rules=RULES_TO_DRIVE, actions=("gas", "back"),
        cameras=(CHASE, replace(CHASE, name="main_second", node="another-uuid", body="Other")),
    )
    world.action("gas", player=1).pressed.fires_at(0)
    world.action("back", player=2).pressed.fires_at(0)

    drawn = world.run(2, 30)

    assert transform_of(drawn, "/World/Car")[2, 3] < -5.0
    assert transform_of(drawn, "/World/Other")[2, 3] > 5.0
    first, second = (numpy.array(camera.placement).reshape(4, 4)[:3, 3] for camera in drawn.cameras)
    assert first[2] < 2.0 < second[2]


def test_a_crash_is_sent_on_as_the_force_the_car_feels(tmp_path: Path):
    world, _ = drive(tmp_path, 60)
    arriving, context = MessageInput(), ProjectContext(str(tmp_path))
    numbers = {name: RecordingOutputPin() for name in ("place", "velocity", "speed", "g_force")}
    each_look = BodyMotion.__wrapped__(motion=arriving, body=ValueInput("Car"), **numbers)
    for moving in world.outputs["motion"].writes:
        arriving.arrived.append(BodiesInMotion.from_bytes(moving.to_bytes()))
        each_look(context)

    felt = numbers["g_force"].writes
    assert felt[10] == pytest.approx(1.0, abs=0.05)
    assert 8.0 < max(felt) < 40.0
    assert max(numbers["speed"].writes) > 8.0
    assert numbers["speed"].writes[-1] < 1.0
    place = numpy.array(numbers["place"].writes[-1].numbers).reshape(4, 4)
    assert place[:3, :3] @ place[:3, :3].T == pytest.approx(numpy.eye(3), abs=1e-6)
    assert context.not_ready is None


def test_a_camera_stands_behind_the_car_swings_after_it_and_cuts_to_where_it_is_put(tmp_path: Path):
    rules = """
def step(world):
    car = world.bodies["Car"]
    if world.action("turn").pressed:
        car.place((0.0, 0.7, 0.0), (0.0, 0.7071068, 0.0, 0.7071068))
    if world.action("away").pressed:
        car.place((40.0, 0.7, 0.0), (0.0, 0.0, 0.0, 1.0))
"""
    scene = a_scene_file(tmp_path, a_car("Car", -10.0))
    world = RunningWorld(tmp_path, scene, FLOOR, CAR, rules=rules, actions=("turn", "away"), cameras=(CHASE,))

    def camera_at(now_ns: int) -> "numpy.ndarray":
        (camera,) = world.look(now_ns).cameras
        assert (camera.name, camera.node, camera.field_of_view) == ("main_chase", "the-uuid-of-chase", 50.0)
        return numpy.array(camera.placement).reshape(4, 4)

    at_first = camera_at(0)
    assert at_first[:3, 3] == pytest.approx((0.0, 2.7, 6.0), abs=0.15)
    # It looks at 1 above the car's middle, along its own -Z.
    toward = numpy.array((0.0, 1.0 - 2.0, -6.0))
    assert -at_first[:3, 2] == pytest.approx(toward / numpy.linalg.norm(toward), abs=1e-6)

    # The car now faces -X, so behind it is +X.
    world.action("turn").pressed.fires_at(1)
    halfway = camera_at(SECOND // 5)[:3, 3]
    assert 0.5 < halfway[0] < 5.9 and 0.5 < halfway[2] < 5.9
    assert camera_at(3 * SECOND)[:3, 3] == pytest.approx((6.0, 2.7, 0.0), abs=0.15)

    world.action("away").pressed.fires_at(3 * SECOND + 1)
    assert camera_at(3 * SECOND + SECOND // 30)[:3, 3] == pytest.approx((40.0, 2.7, 6.0), abs=0.15)


def test_a_camera_is_the_same_once_it_has_traveled():
    assert ChaseCameraState.from_bytes(CHASE.to_bytes()) == CHASE


def test_the_brake_lights_follow_the_brakes_and_not_the_animation_of_the_scene(tmp_path: Path):
    lights = "".join(
        f"""
        def Xform "{name}"
        {{
            double3 xformOp:translate = ({x}, 0.1, 0.24)
            float3 xformOp:scale.timeSamples = {{ 0: (0.02, 0.03, 0.02), 7: (0.02, 0.03, 0.02), 9: (2, 3, 2), 30: (2, 3, 2), 33: (0.02, 0.03, 0.02) }}
            uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:scale"]
{a_box("Lens", (0.0, 0.0, 0.0), (0.01, 0.01, 0.01))}
        }}
"""
        for name, x in (("BrakesLeft", -0.05), ("BrakesRight", 0.05))
    )
    rules = """
def step(world):
    car = world.bodies["Car"]
    held = lambda action: world.action(action).held
    if held("coast"):
        car.drive(brake=500.0, brake_lights=False)
    else:
        car.drive(brake=9000.0 * held("brake"))
"""
    scene = a_scene_file(tmp_path, a_car("Car", 0.0).rstrip().removesuffix("}") + lights + "    }\n")
    body = replace(CAR, brake_lights="Brakes*")
    world = RunningWorld(tmp_path, scene, FLOOR, body, rules=rules, actions=("brake", "coast"))

    def drawn_at(now_ns: int) -> "list[float]":
        """How much of its full size each light is drawn at."""
        drawn = world.look(now_ns)
        each = [transform_of(drawn, f"/World/Car/{name}") for name in ("BrakesLeft", "BrakesRight")]
        assert [tuple(light[:3, 3]) for light in each] == [pytest.approx((x, 0.1, 0.24)) for x in (-0.05, 0.05)]
        sizes = [numpy.diag(light)[:3] / (2.0, 3.0, 2.0) for light in each]
        assert all(size == pytest.approx(numpy.full(3, size[0])) for size in sizes)
        return [float(size[0]) for size in sizes]

    lit, out = pytest.approx([1.0, 1.0]), pytest.approx([0.01, 0.01])
    assert drawn_at(0) == out
    world.action("brake").pressed.fires_at(SECOND)
    assert drawn_at(SECOND + SECOND // 10) == lit
    world.action("brake").released.fires_at(2 * SECOND)
    assert drawn_at(2 * SECOND + SECOND // 10) == out
    world.action("coast").pressed.fires_at(3 * SECOND)
    assert drawn_at(3 * SECOND + SECOND // 10) == out
    world.action("coast").released.fires_at(4 * SECOND)
    world.action("brake").pressed.fires_at(4 * SECOND)
    assert drawn_at(4 * SECOND + SECOND // 10) == lit
    world.reset.fires_at(5 * SECOND)
    assert drawn_at(5 * SECOND) == out
    assert world.ctx.not_ready is None


ROCKING_CAR = """
        def Xform "Rocks"
        {
            double3 xformOp:translate.timeSamples = { 0: (0, 0.01, 0), 10: (0, 0.3, 0) }
            uniform token[] xformOpOrder = ["xformOp:translate"]
            def SpatialAudio "Engine"
            {
                uniform asset filePath = @engine.wav@
            }
""" + a_box("Shell", (0.0, 0.1, 0.0), (0.1, 0.05, 0.1)) + "        }\n    }\n"


def test_what_the_scene_rocks_stays_on_the_car_as_the_scene_rests(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_car("Car", 0.0).rstrip().removesuffix("}") + ROCKING_CAR)
    world = RunningWorld(tmp_path, scene, FLOOR, replace(CAR, held_still="Rocks, Rocks/Shell"))

    world.scene.arrived.append(replace(scene, animated_at=0.3))
    drawn = world.run(1, 30)

    assert transform_of(drawn, "/World/Car/Rocks") == pytest.approx(numpy.array([[1, 0, 0, 0], [0, 1, 0, 0.01], [0, 0, 1, 0], [0, 0, 0, 1]]))
    assert transform_of(drawn, "/World/Car/Rocks/Shell")[:3, 3] == pytest.approx((0.0, 0.1, 0.0))
    assert world.ctx.not_ready is None


def test_the_rules_play_the_sounds_of_a_car_as_it_is_driven_until_it_starts_over(tmp_path: Path):
    rules = """
def step(world):
    car = world.bodies["Car"]
    if world.action("gas").held:
        car.play("Rocks/Engine", gain=0.5, pace=2)
    if world.action("other").held:
        car.play("Horn")
"""
    scene = a_scene_file(tmp_path, a_car("Car", 0.0).rstrip().removesuffix("}") + ROCKING_CAR)
    world = RunningWorld(tmp_path, scene, FLOOR, CAR, rules=rules, actions=("gas", "other"))
    assert world.look(0).sounds == ()
    world.action("gas").pressed.fires_at(SECOND)
    assert world.look(SECOND + SECOND // 10).sounds == (SoundPlayed("/World/Car/Rocks/Engine", 0.5, 2.0),)
    world.pins["speed"].value = 0.5
    assert [(sound.gain, sound.pace) for sound in world.look(SECOND + SECOND // 5).sounds] == [(0.5, 1.0)]
    world.pins["speed"].value = 0.0
    assert [(sound.gain, sound.pace) for sound in world.look(SECOND + SECOND // 4).sounds] == [(0.0, 0.0)]
    world.pins["speed"].value = 1.0
    world.reset.fires_at(2 * SECOND)
    assert world.look(2 * SECOND).sounds == ()
    world.action("other").pressed.fires_at(3 * SECOND)
    world.look(3 * SECOND + SECOND // 10)
    assert world.ctx.not_ready is not None and "Car has no sound Horn; it has Rocks/Engine" in world.ctx.not_ready


def test_a_sound_played_at_no_number_stops_the_rules_and_says_so(tmp_path: Path):
    rules = "def step(world):\n    world.bodies['Car'].play('Rocks/Engine', pace=float('nan'))\n"
    scene = a_scene_file(tmp_path, a_car("Car", 0.0).rstrip().removesuffix("}") + ROCKING_CAR)
    world = RunningWorld(tmp_path, scene, FLOOR, CAR, rules=rules)
    assert world.run(1, 30).sounds == ()
    assert world.ctx.not_ready is not None and "the pace nan of Rocks/Engine is not finite" in world.ctx.not_ready


def test_a_restored_world_has_its_brake_lights_and_sounds_as_they_were_saved(tmp_path: Path):
    rules = """
def step(world):
    car = world.bodies["Car"]
    if world.step == 1 and world.score == 0.0:
        car.drive(brake=9000.0)
        car.play("Rocks/Engine", gain=0.5)
        saved = world.save()
        car.drive()
        car.play("Rocks/Engine", gain=1.0)
        world.restore(saved)
        world.score = 1.0 + car.brake_lights_on
"""
    scene = a_scene_file(tmp_path, a_car("Car", 0.0).rstrip().removesuffix("}") + ROCKING_CAR)
    world = RunningWorld(tmp_path, scene, FLOOR, CAR, rules=rules)
    assert [sound.gain for sound in world.run(1, 30).sounds] == [0.5]
    assert world.ctx.not_ready is None
    assert world.score == 2.0


def test_a_mesh_is_collided_with_as_it_is_drawn(tmp_path: Path):
    """Two curbs with a road between them are one mesh, which as a box would fill the road."""
    curbs = """
    def Mesh "Curbs"
    {
        point3f[] points = [(-9, 1, -20), (-3, 1, -20), (-3, 1, 20), (-9, 1, 20), (3, 1, -20), (9, 1, -20), (9, 1, 20), (3, 1, 20)]
        int[] faceVertexCounts = [4, 4]
        int[] faceVertexIndices = [0, 1, 2, 3, 4, 5, 6, 7]
    }
"""
    scene = a_scene_file(
        tmp_path, curbs, a_box("OnTheRoad", (0.0, 2.0, 0.0)), a_box("OnTheCurb", (6.0, 2.0, 0.0))
    )
    bodies = (BodyState("/World/Curbs", moved_by="nothing", shape="mesh"), BodyState("/World/On*"))
    drawn = RunningWorld(tmp_path, scene, FLOOR, *bodies).run(2, 30)

    assert transform_of(drawn, "/World/OnTheRoad")[1, 3] == pytest.approx(0.5, abs=0.02)
    assert transform_of(drawn, "/World/OnTheCurb")[1, 3] == pytest.approx(1.5, abs=0.02)


@pytest.mark.parametrize(
    "body, why",
    [
        (replace(CAR, wheels="Tire*"), "it draws no wheel Tire*"),
        (replace(CAR, moved_by="rules"), "only a body moved by physics rolls on wheels"),
        (replace(CAR, brake_lights="Lamp*"), "it draws no brake light Lamp*"),
        (replace(CAR, held_still="Roof"), "it draws no object Roof"),
        (replace(CAR, held_still="Wheel*"), "is held still and is one of its wheels"),
        (replace(CAR, wheels="", brake_lights="Body"), "only a body on wheels brakes"),
        (replace(CAR, wheels="", shape="mesh"), "physics does not move"),
        (replace(CAR, wheels="", shape="mesh", size=(1.0, 1.0, 1.0)), "a mesh is as large as its object"),
    ],
)
def test_a_car_that_cannot_be_says_why(tmp_path: Path, body: BodyState, why: str):
    world = RunningWorld(tmp_path, a_scene_file(tmp_path, a_car("Car", 0.0)), FLOOR, body, cameras=(CHASE,))
    world.look(0)
    assert world.ctx.not_ready is not None
    assert why in world.ctx.not_ready
    assert "the camera main_chase follows nothing: the world has no body Car" in world.ctx.not_ready


@pytest.mark.parametrize("scale", [(1, 1, 1), (-1, 1, 1), (1, 1, -1)])
@pytest.mark.parametrize("faces, axis, way", [("+x", 0, 1), ("-x", 0, -1), ("+z", 2, 1), ("-z", 2, -1)])
def test_a_car_drives_the_way_its_object_faces_mirrored_or_not(
    tmp_path: Path, scale: "tuple[int, int, int]", faces: Any, axis: int, way: int
):
    wheels = "".join(
        a_box(f"Wheel{index}", (x, 0.3, z), (0.5, 0.6, 0.5)) for index, (x, z) in enumerate(((-1, -1), (1, -1), (-1, 1), (1, 1)))
    )
    car = f"""
    def Xform "Car"
    {{
        float3 xformOp:scale = {scale}
        uniform token[] xformOpOrder = ["xformOp:scale"]
{a_box("Body", (0.0, 0.8, 0.0), (1.5, 0.8, 1.5))}
{wheels}
    }}
"""
    rules = "def step(world):\n    world.bodies['Car'].drive(force=4000.0)\n"
    world = RunningWorld(
        tmp_path, a_scene_file(tmp_path, car), FLOOR, replace(CAR, faces=faces), rules=rules, cameras=(CHASE,)
    )
    camera = numpy.array(world.look(0).cameras[0].placement).reshape(4, 4)
    went = transform_of(world.run(1, 30), "/World/Car")[:3, 3]

    ahead = numpy.zeros(3)
    ahead[axis] = way * scale[axis]
    assert went @ ahead > 1.0
    assert (camera[:3, 3] - (10.0, 0.0, 0.0)) @ ahead < -5.0


def test_a_car_that_is_a_mesh_over_its_wheels_is_measured_with_them(tmp_path: Path):
    wheels = "".join(
        a_box(f"Wheel{index}", (x, -0.5, z), (0.2, 0.6, 0.6)) for index, (x, z) in enumerate(((-1, -1), (1, -1), (-1, 1), (1, 1)))
    )
    shell = a_box("Car", (0.0, 1.0, 0.0), (2.0, 2.0, 2.0)).rstrip()
    scene = a_scene_file(tmp_path, shell.removesuffix("}") + wheels + "    }\n", a_box("Crate", (0.0, 1.0, 5.0)))
    rules = "def step(world):\n    world.bodies['Car'].drive(force=-4000.0)\n"
    world = RunningWorld(tmp_path, scene, FLOOR, CAR, BodyState("/World/Crate"), rules=rules)

    drawn = world.run(3, 30)

    assert world.ctx.not_ready is None
    assert transform_of(drawn, "/World/Crate")[2, 3] > 5.5


def test_a_mass_changed_as_the_world_runs_changes_how_the_car_gains_speed_and_measures_nothing_again(tmp_path: Path):
    world = RunningWorld(
        tmp_path, a_scene_file(tmp_path, a_car("Car", 0.0)), FLOOR, CAR, rules=RULES_TO_DRIVE, actions=("gas",)
    )
    world.action("gas").pressed.fires_at(0)
    world.run(1, 30)
    speeds = [motion.bodies["/World/Car"].velocity[2] for motion in world.outputs["motion"].writes]
    world.pins["bodies"].value = (world.pins["bodies"].value[0], WiredBody(replace(CAR, mass=12000.0)))
    world.run(1, 30, SECOND)
    after = world.outputs["motion"].writes[-1].bodies["/World/Car"].velocity[2]

    assert speeds[-1] < -5.0
    assert after - speeds[-1] == pytest.approx(-8000.0 / 12000.0, abs=0.1)


def test_a_car_whose_wheels_have_no_size_stays_a_body_others_hit(tmp_path: Path):
    car = a_box("Car", (0.0, 3.0, 0.0)).rstrip().removesuffix("}") + """
        def Mesh "Wheel"
        {
            point3f[] points = [(-1, 0, 0), (0, 0, 0), (1, 0, 0)]
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
        }
    }
"""
    world = RunningWorld(tmp_path, a_scene_file(tmp_path, car), FLOOR, CAR)

    drawn = world.run(2, 30)

    assert world.ctx.not_ready is not None and "/World/Car rolls on no wheels" in world.ctx.not_ready
    # It is as large as what is above its wheels.
    assert transform_of(drawn, "/World/Car")[1, 3] == pytest.approx(0.0, abs=0.02)
    assert world.outputs["hit"].writes == [True]

    world.pins["bodies"].value = (world.pins["bodies"].value[0], WiredBody(replace(CAR, mass=900.0)))
    world.look(3 * SECOND)
    assert world.ctx.not_ready is not None and "/World/Car rolls on no wheels" in world.ctx.not_ready


def test_a_camera_that_swings_in_at_once_is_behind_a_car_turned_right_around(tmp_path: Path):
    rules = """
def step(world):
    if world.action("turn").pressed:
        world.bodies["Car"].place((0.0, 0.7, 0.0), (0.0, 1.0, 0.0, 0.0))
"""
    chase = replace(CHASE, swings_in=0.0)
    scene = a_scene_file(tmp_path, a_car("Car", -10.0))
    world = RunningWorld(tmp_path, scene, FLOOR, CAR, rules=rules, actions=("turn",), cameras=(chase,))
    world.look(0)
    world.action("turn").pressed.fires_at(1)
    (camera,) = world.look(2 * SECOND // 120).cameras
    assert numpy.array(camera.placement).reshape(4, 4)[:3, 3] == pytest.approx((0.0, 2.7, -6.0), abs=0.15)


def test_a_camera_with_a_wall_behind_it_comes_in_at_once_and_goes_out_again_slowly(tmp_path: Path):
    # The wall's near side is 3 behind the car's middle, where a camera 6 behind would be inside it.
    scene = a_scene_file(tmp_path, a_car("Car", 0.0), a_box("Wall", (0.0, 5.0, 8.0), (40.0, 10.0, 10.0)))
    rules = """
def step(world):
    car = world.bodies["Car"]
    if world.action("out").pressed:
        car.velocity = (0.0, 0.0, -20.0)
"""
    world = RunningWorld(tmp_path, scene, FLOOR, WALL, CAR, rules=rules, actions=("out",), cameras=(CHASE,))

    def behind_the_car(now_ns: int) -> float:
        shown = world.look(now_ns)
        (camera,) = shown.cameras
        return numpy.array(camera.placement).reshape(4, 4)[2, 3] - transform_of(shown, "/World/Car")[2, 3]

    assert 2.5 < behind_the_car(0) < 3.0
    assert 2.5 < behind_the_car(SECOND) < 3.0
    world.action("out").pressed.fires_at(SECOND + 1)
    assert 3.0 < behind_the_car(SECOND + SECOND // 4) < 5.5
    assert behind_the_car(3 * SECOND) == pytest.approx(6.0, abs=0.1)


def test_a_camera_stands_all_the_way_behind_a_small_body_on_the_floor(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_box("Box", (0.0, 0.15, 0.0), (0.3, 0.3, 0.3)))
    chase = replace(CHASE, body="Box", looks_above=0.0)
    world = RunningWorld(tmp_path, scene, FLOOR, BodyState("/World/Box"), cameras=(chase,))
    (camera,) = world.look(SECOND).cameras
    assert numpy.array(camera.placement).reshape(4, 4)[:3, 3] == pytest.approx((10.0, 2.15, 6.0), abs=0.05)


def test_a_camera_stands_by_while_its_world_is_off(tmp_path: Path):
    scene = a_scene_file(tmp_path, a_car("Car", 0.0))
    world = RunningWorld(tmp_path, scene, FLOOR, CAR, cameras=(CHASE,), running=False)
    off = world.look(0)
    assert (off.added, [each.name for each in off.cameras]) == ((), [CHASE.name])
    world.pins["running"].value = True
    assert world.look(SECOND).cameras == off.cameras, "it starts from where it stood"
    world.pins["running"].value = False
    assert world.look(2 * SECOND) == off
    world.pins["cameras"].value = (WiredCamera(CHASE), WiredCamera(replace(CHASE, node="another", name="another")))
    assert len(world.look(3 * SECOND).cameras) == 2, "one linked while it is off stands by too"
