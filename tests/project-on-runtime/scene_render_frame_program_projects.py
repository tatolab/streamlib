# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The stand-in scene drawn by Scene Render from a camera that stands still, each frame recorded,
into the node that reports the picture it holds steady at each size: at one width, or another;
or with a video playing into a camera card of the scene, into the node that reports how many of
its pictures differ, or a video one frame of which the GPU holds back; or with new face points arriving each tick. And the virtual set with 50
cubes, each with a Preview Surface of its own, drawn from a camera orbiting it."""

import hashlib
import json
import re
import shutil
from pathlib import Path
from typing import Any

from scene_render_card_held_back_probes import (
    PlaysAVideoWithOneFrameHeldBack,
    ReportsEachColorTheCardTurnsTo,
)
from scene_render_frame_program_probes import (
    PlaysAVideo,
    ReportsEachSteadyPicture,
    ReportsHowManyPicturesDiffer,
    WritesFacePoints,
)
from scene_render_stepped_stand_in_scene import STAND_IN_SCENE_ASSET, STAND_IN_SCENE_PATH, stand_in_scene_text
from tatolab.scene import Scene, SceneRender
from tatolab.sdk import Asset, CompBuilder, graph_generator

#: The lines holding an attribute's time samples in the stand-in scene, beside its default value.
TIME_SAMPLES_OF_AN_ATTRIBUTE = re.compile(r"^ *\w+ [\w:]+\.timeSamples = \{[^}]*\}\n", re.MULTILINE)

#: The camera card the video plays into, which the still stand-in scene holds in view.
CAMERA_CARD_PATH = "/World/Card"
CAMERA_CARD = """    def CameraCard "Card"
    {
        float height = 0.8
        double3 xformOp:translate = (0.6, 0.6, 0.6)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
"""
#: A second camera on the still stand-in scene, where it stands, and the size it is drawn at.
SIDE_CAMERA_PATH = "/World/Side"
#: The camera the stand-in scene has of its own.
STAND_IN_CAMERA_PATH = "/World/Shot"
SIDE_CAMERA = """    def Camera "Side"
    {
        float focalLength = 28
        float horizontalAperture = 36
        float verticalAperture = 36
        float2 clippingRange = (0.1, 50)
        double3 xformOp:translate = (2.2, 1.6, 3)
        float3 xformOp:rotateXYZ = (-18, 36, 0)
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateXYZ"]
    }
"""
SIDE_CAMERA_EXTENT = 160
#: Where a camera card and a second camera are written into the stand-in scene: ahead of its camera.
AHEAD_OF_THE_CAMERA = '    def Camera "Shot"'

#: The widths Scene Render draws at, before and after it is resized, at one height.
FIRST_WIDTH = 320
RESIZED_WIDTH = 400
HEIGHT = 180


def the_stand_in_scene_drawn(comp_builder: CompBuilder, width: int, **input_values: object) -> Any:
    """The stand-in scene into Scene Render at `width`, its picture neither anti-aliased nor
    reflecting, each of which moves it from frame to frame, with `input_values` besides.

    Its light does not bounce: a device tracing rays on the CPU takes seconds over the first frames
    that trace them, longer than a frame program's answer and a CPU read of a picture are waited for."""
    scene = comp_builder.add(Scene, name="scene", input_values={"scene": Asset(STAND_IN_SCENE_ASSET)})
    scene_render = comp_builder.add(
        SceneRender,
        name="scene_render",
        input_values={
            "width": width,
            "height": HEIGHT,
            "anti_aliasing": False,
            "reflections": False,
            "bounced_light": False,
            **input_values,
        },
    )
    comp_builder.connect(scene.output("stage"), scene_render.input("scene"))
    return scene_render


def the_stand_in_scene_held_steady(comp_builder: CompBuilder, width: int) -> None:
    """The stand-in scene drawn at `width` into the node that reports each steady picture. With no
    anti-aliasing, whose history the frame program holds, bounced light would read a picture the node
    keeps, which a new size replaces with a request."""
    scene_render = the_stand_in_scene_drawn(comp_builder, width)
    steady = comp_builder.add(ReportsEachSteadyPicture, name="steady")
    comp_builder.connect(scene_render.output("render"), steady.input("picture"))


@graph_generator
def the_stand_in_scene_with_a_video_playing_into_its_camera_card(comp_builder: CompBuilder) -> None:
    """The stand-in scene drawn with a video playing into its camera card, into the node that
    reports how many of Scene Render's pictures differ."""
    scene_render = the_stand_in_scene_drawn(comp_builder, FIRST_WIDTH, **{"cards.0.prim": CAMERA_CARD_PATH})
    video = comp_builder.add(PlaysAVideo, name="video")
    differing = comp_builder.add(ReportsHowManyPicturesDiffer, name="differing")
    comp_builder.connect(video.output("video"), scene_render.input("cards.0.video"))
    comp_builder.connect(scene_render.output("render"), differing.input("picture"))


@graph_generator
def the_stand_in_scene_with_a_held_back_frame_in_its_camera_card(comp_builder: CompBuilder) -> None:
    """The stand-in scene drawn with a video, one frame of which the GPU holds back, and its mask
    in its camera card, into the node that reports each color the card turns to."""
    scene_render = the_stand_in_scene_drawn(comp_builder, FIRST_WIDTH, **{"cards.0.prim": CAMERA_CARD_PATH})
    video = comp_builder.add(PlaysAVideoWithOneFrameHeldBack, name="video")
    colors = comp_builder.add(ReportsEachColorTheCardTurnsTo, name="colors")
    comp_builder.connect(video.output("video"), scene_render.input("cards.0.video"))
    comp_builder.connect(video.output("mask"), scene_render.input("cards.0.mask"))
    comp_builder.connect(scene_render.output("render"), colors.input("picture"))


@graph_generator
def the_stand_in_scene_held_steady_at_the_first_width(comp_builder: CompBuilder) -> None:
    the_stand_in_scene_held_steady(comp_builder, FIRST_WIDTH)


@graph_generator
def the_stand_in_scene_held_steady_at_the_resized_width(comp_builder: CompBuilder) -> None:
    the_stand_in_scene_held_steady(comp_builder, RESIZED_WIDTH)


@graph_generator
def the_stand_in_scene_with_face_points_arriving(comp_builder: CompBuilder) -> None:
    """The stand-in scene drawn with new face points arriving each tick, into the node that
    reports how many of Scene Render's pictures differ, once it has counted them."""
    scene_render = the_stand_in_scene_drawn(comp_builder, FIRST_WIDTH)
    points = comp_builder.add(WritesFacePoints, name="points")
    differing = comp_builder.add(ReportsHowManyPicturesDiffer, name="differing")
    comp_builder.connect(points.output("face_points"), scene_render.input("face_points"))
    comp_builder.connect(scene_render.output("render"), differing.input("picture"))


@graph_generator
def the_stand_in_scene_through_two_cameras_and_through_the_second_alone(comp_builder: CompBuilder) -> None:
    """The still stand-in scene drawn by one Scene Render through its own camera and the side one, and
    by another, over a scene loaded for itself, through the side one alone, each picture into a node
    reporting it once steady."""
    through_both = the_stand_in_scene_drawn(
        comp_builder,
        FIRST_WIDTH,
        **{
            "camera": STAND_IN_CAMERA_PATH,
            "more_cameras.0.camera": SIDE_CAMERA_PATH,
            "more_cameras.0.width": SIDE_CAMERA_EXTENT,
            "more_cameras.0.height": SIDE_CAMERA_EXTENT,
        },
    )
    scene_alone = comp_builder.add(
        Scene, name="scene_alone", input_values={"scene": Asset(STAND_IN_SCENE_ASSET)}
    )
    alone = comp_builder.add(
        SceneRender,
        name="side_alone",
        input_values={
            "camera": SIDE_CAMERA_PATH,
            "width": SIDE_CAMERA_EXTENT,
            "height": SIDE_CAMERA_EXTENT,
            "anti_aliasing": False,
            "reflections": False,
            "bounced_light": False,
        },
    )
    comp_builder.connect(scene_alone.output("stage"), alone.input("scene"))
    for name, picture in (
        ("first", through_both.output("render")),
        ("side", through_both.output("more_cameras.0.render")),
        ("side_by_itself", alone.output("render")),
    ):
        steady = comp_builder.add(ReportsEachSteadyPicture, name=name)
        comp_builder.connect(picture, steady.input("picture"))


def write_the_stand_in_scene_seen_from_a_still_camera(
    project_directory: Path, with_a_camera_card: bool = False, with_a_side_camera: bool = False
) -> None:
    """Write the stand-in scene without its time samples, its camera standing at its default
    values, with `CAMERA_CARD` in view where `with_a_camera_card` and `SIDE_CAMERA` where
    `with_a_side_camera`, and its asset sidecar into `project_directory`."""
    text = TIME_SAMPLES_OF_AN_ATTRIBUTE.sub("", stand_in_scene_text())
    if with_a_camera_card:
        text = text.replace(AHEAD_OF_THE_CAMERA, CAMERA_CARD + AHEAD_OF_THE_CAMERA, 1)
    if with_a_side_camera:
        text = text.replace(AHEAD_OF_THE_CAMERA, SIDE_CAMERA + AHEAD_OF_THE_CAMERA, 1)
    content = text.encode("utf-8")
    scene = project_directory / STAND_IN_SCENE_PATH
    scene.parent.mkdir(parents=True, exist_ok=True)
    scene.write_bytes(content)
    (scene.parent / f"{scene.name}.asset.json").write_text(
        json.dumps(
            {
                "asset": STAND_IN_SCENE_ASSET,
                "content_byte_len": len(content),
                "content_sha256": hashlib.sha256(content).hexdigest(),
                "import_settings": {},
                "kind": "scene",
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )


#: The stress project of the virtual set with 50 cubes, each bound to a Preview Surface of its own
#: over 12 shaders, its camera orbiting the desk one time code a frame.
FIFTY_MATERIALS_CAMERA_ORBITING = (
    Path(__file__).resolve().parent / "stress-projects/virtual-set-50-materials-camera-orbiting.comp.json"
)
#: The virtual set's scene folder, and the asset its scene is named by in a comp.
VIRTUAL_SET_SCENES = Path(__file__).resolve().parents[2] / "examples/virtual-set/scenes"
VIRTUAL_SET_SCENE_ASSET = "17a9acc7-80bd-4da7-ad14-61cfa9e5f153"
#: The size the orbiting camera's frames are drawn at.
ORBITING_WIDTH, ORBITING_HEIGHT = 320, 180


def the_overrides_of_the_fifty_materials() -> str:
    """The layer the 50-material stress project lays over the virtual set: its cubes, their
    materials, and the camera's orbit."""
    comp = json.loads(FIFTY_MATERIALS_CAMERA_ORBITING.read_text(encoding="utf-8"))
    (scene,) = [node for node in comp["nodes"] if node["type"] == "tatolab.scene:Scene"]
    return scene["input_values"]["overrides"]


@graph_generator
def the_fifty_materials_from_an_orbiting_camera(comp_builder: CompBuilder) -> None:
    """The virtual set with 50 cubes of Preview Surfaces of their own, drawn by Scene Render from
    its camera orbiting the desk, a new time code each frame. It is drawn small and its light does
    not bounce, as a device drawing on the CPU draws less than a frame a second of it larger."""
    scene = comp_builder.add(
        Scene,
        name="scene",
        input_values={"scene": Asset(VIRTUAL_SET_SCENE_ASSET), "overrides": the_overrides_of_the_fifty_materials()},
    )
    scene_render = comp_builder.add(
        SceneRender,
        name="scene_render",
        input_values={
            "width": ORBITING_WIDTH,
            "height": ORBITING_HEIGHT,
            "play_camera_time_samples": True,
            "bounced_light": False,
        },
    )
    comp_builder.connect(scene.output("stage"), scene_render.input("scene"))


def write_the_virtual_set(project_directory: Path) -> None:
    """Copy the virtual set's scene, props and textures, with their asset sidecars, into
    `project_directory`."""
    shutil.copytree(VIRTUAL_SET_SCENES, project_directory / "scenes")
