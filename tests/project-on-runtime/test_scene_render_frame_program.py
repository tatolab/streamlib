# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render declares its frame once as a frame program and runs every later frame from what
that frame changes, which reaches the engine through shared memory. All a frame asks the engine
over the node's socket is a slot new to an output pool, and the ranges of the meshes in view
written again as what a moving camera sees changes.

Scene Render reports of each frame how many bytes of requests the engine has read from the
node's socket, which a recording of its project holds. On the stepped stand-in scene, its camera moving through its time samples, that
count holds past the first two frames the camera moves in while every picture is the one
`scene_render_stepped_picture_hashes.json` records for the device. And Scene Render resized while
it plays, its camera standing still, draws its new size with no request: its picture at the new
size is the one a Scene Render started at that size draws, and the count holds across the resize.
A video playing into a camera card of the scene lands each of its frames with no request either,
while the pictures show it, and so do new face points arriving each tick. And the virtual set
with 50 cubes of Preview Surfaces of their own, its camera orbiting, which changes the values
of every material's draw each frame, runs frame after frame from one declaration of its program:
its epoch holds, and the count grows by those ranges alone.
"""

import json
from collections.abc import Callable
from pathlib import Path

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import write_a_one_comp_project_of_a_suite_comp_function
from scene_render_frame_program_probes import (
    DIFFERING_PICTURES_MARKER,
    FACE_POINT_COUNT,
    PICTURES_COUNTED,
    PICTURES_OF_THE_FINAL_STRETCH,
)
from scene_render_frame_program_projects import (
    HEIGHT,
    RESIZED_WIDTH,
    the_fifty_materials_from_an_orbiting_camera,
    the_stand_in_scene_with_a_video_playing_into_its_camera_card,
    the_stand_in_scene_with_face_points_arriving,
    the_stand_in_scene_held_steady_at_the_first_width,
    the_stand_in_scene_held_steady_at_the_resized_width,
    write_the_stand_in_scene_seen_from_a_still_camera,
    write_the_virtual_set,
)
from scene_render_frame_program_recordings import (
    CAMERA_TIME_CODE,
    DECLARATIONS,
    FACE_POINTS,
    REQUEST_BYTES,
    VALUE_BYTES,
    SceneRenderFramesRecorded,
    a_recording_of_frames,
)
from scene_render_frame_program_records import (
    A_KERNEL_OF_RESTED_VALUES_ASKED_FOR,
    SURFACES_DRAWN_MATTE,
    requests_past_those_for_new_pool_slots,
    requests_past_those_of_a_moving_camera,
)
from scene_render_frame_program_waits import (
    await_a_steady_picture_drawn_through_every_kernel,
    await_every_surface_kernel,
)
from scene_render_stepped_probes import PICTURES_HASHED
from scene_render_stepped_projects import the_stand_in_scene_drawn_on_a_stepped_clock
from scene_render_stepped_stand_in_scene import write_the_stand_in_scene
from tatolab.scene.scene_render_frame_program import ARENA_BYTES_FOR_VALUES
from test_moq_gateway_nodes import set_input_values_while_playing
from test_scene_render_stepped_pictures import (
    RECORDED_HASHES,
    SELECTED_DEVICE_LOG_LINE,
    await_every_surface_drawn_through_its_shader,
    host_cpu_model,
    of_a_run_with_every_tick_answered,
    pictures_hashed_once_the_camera_moves,
)

pytestmark = pytest.mark.requires_gpu

PICTURES_REPORTED_TIMEOUT_SECONDS = 600.0
#: The fewest pictures of the final stretch a video still playing into a camera card changes:
#: more than the one change a single frame landing and then holding makes.
CHANGES_OF_A_VIDEO_STILL_PLAYING = 3
#: The later frames of a run that ask only for slots new to the node, and the frames before them
#: since the last kernel of its surfaces is ready, for the declaration that takes it up.
LATER_FRAMES_ASKING_NOTHING_ELSE, SETTLING_FRAMES = 30, 30
#: The kernels Scene Render builds off the frame for the stand-in scene, each taken up by declaring
#: the frame program again: its camera cards' view's, its plain Preview Surfaces' MaterialX one, and
#: that one again with what rested built in.
KERNELS_BUILT_OFF_THE_FRAME = 3


def test_the_frames_after_the_first_ask_the_engine_nothing_while_each_picture_is_the_recorded_one(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    def drawn_by_a_run(project_directory: Path) -> "tuple[TatolabdUnderTest, tuple[list[dict], list[int]]]":
        run = write_a_one_comp_project_of_a_suite_comp_function(
            project_directory, the_stand_in_scene_drawn_on_a_stepped_clock
        )
        write_the_stand_in_scene(project_directory)
        tatolabd = start_tatolabd_running_project(run)
        project_id = await_every_surface_drawn_through_its_shader(tatolabd)
        frames = SceneRenderFramesRecorded(tatolabd.local_api_client(), project_id)
        pictures = pictures_hashed_once_the_camera_moves(tatolabd, project_id)
        frames.stop()
        # The camera plays from the frame it starts at to the last one recorded.
        frames_it_plays = len(frames.values_of_each_frame(CAMERA_TIME_CODE))
        assert frames_it_plays >= PICTURES_HASHED, f"the recording holds {frames_it_plays} frames of a playing camera"
        counts = frames.values_of_each_frame(REQUEST_BYTES)[-frames_it_plays:]
        tatolabd.interrupt()
        tatolabd.await_clean_exit()
        return tatolabd, (pictures, counts)

    tatolabd, (pictures, counts) = of_a_run_with_every_tick_answered(drawn_by_a_run, tmp_path / "stepped")

    assert requests_past_those_for_new_pool_slots(counts[1:]) == [], (
        f"a frame after the first two asked the engine something over the node's socket: {counts}"
    )

    (device,) = set(SELECTED_DEVICE_LOG_LINE.findall(tatolabd.stderr_text))
    first_project_time_ns = pictures[0]["project_time_ns"]
    drawn = [
        {
            "since_the_first_picture_ns": picture["project_time_ns"] - first_project_time_ns,
            "shape": picture["shape"],
            "sha256": picture["sha256"],
        }
        for picture in pictures
    ]
    recorded = json.loads(RECORDED_HASHES.read_text(encoding="utf-8"))["pictures_by_device"]
    device_on_this_host = f"{device} on {host_cpu_model()}"
    if device_on_this_host in recorded:
        assert drawn == recorded[device_on_this_host], (
            f"{device_on_this_host} draws other pictures than {RECORDED_HASHES.name} records for it"
        )
    else:
        assert len({picture["sha256"] for picture in drawn}) > PICTURES_HASHED // 2, (
            "the moving camera draws a new picture each step"
        )


def test_a_scene_render_resized_while_it_plays_draws_the_new_size_asking_the_engine_nothing(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    resized_directory = tmp_path / "resized"
    run = write_a_one_comp_project_of_a_suite_comp_function(
        resized_directory, the_stand_in_scene_held_steady_at_the_first_width
    )
    write_the_stand_in_scene_seen_from_a_still_camera(resized_directory)
    tatolabd = start_tatolabd_running_project(run)
    project_id = tatolabd.await_the_latest_project_loaded()
    first = await_a_steady_picture_drawn_through_every_kernel(tatolabd, PICTURES_REPORTED_TIMEOUT_SECONDS)
    frames = SceneRenderFramesRecorded(tatolabd.local_api_client(), project_id)
    set_input_values_while_playing(
        tatolabd.local_api_client(), project_id, [("scene_render", "width", RESIZED_WIDTH)]
    )
    resized_shape = [HEIGHT, RESIZED_WIDTH, 4]
    resized = await_a_steady_picture_drawn_through_every_kernel(
        tatolabd, PICTURES_REPORTED_TIMEOUT_SECONDS, resized_shape
    )
    frames.stop()
    across_the_resize = frames.values_of_each_frame(REQUEST_BYTES)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert first["shape"] != resized_shape
    assert len(across_the_resize) > 2, "the recording holds the frames across the resize"
    asked = requests_past_those_for_new_pool_slots(across_the_resize)
    assert asked == [], (
        f"a frame asked the engine something other than for a new pool slot across the resize: {asked}"
    )

    started_directory = tmp_path / "started-at-the-resized-width"
    run = write_a_one_comp_project_of_a_suite_comp_function(
        started_directory, the_stand_in_scene_held_steady_at_the_resized_width
    )
    write_the_stand_in_scene_seen_from_a_still_camera(started_directory)
    tatolabd = start_tatolabd_running_project(run)
    started_at_it = await_a_steady_picture_drawn_through_every_kernel(tatolabd, PICTURES_REPORTED_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert started_at_it == {**resized, "pid": started_at_it["pid"]}, (
        "the picture Scene Render draws once resized is the one it draws started at that size"
    )


def test_a_video_playing_into_a_camera_card_lands_each_frame_asking_the_engine_nothing(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory = tmp_path / "card"
    run = write_a_one_comp_project_of_a_suite_comp_function(
        project_directory, the_stand_in_scene_with_a_video_playing_into_its_camera_card
    )
    write_the_stand_in_scene_seen_from_a_still_camera(project_directory, with_a_camera_card=True)
    tatolabd = start_tatolabd_running_project(run)
    reported = tatolabd.await_marker(DIFFERING_PICTURES_MARKER, timeout=PICTURES_REPORTED_TIMEOUT_SECONDS)
    await_every_surface_kernel(tatolabd, PICTURES_REPORTED_TIMEOUT_SECONDS)
    counts = a_recording_of_frames(
        tatolabd.local_api_client(),
        tatolabd.await_the_latest_project_loaded(),
        SETTLING_FRAMES + LATER_FRAMES_ASKING_NOTHING_ELSE,
    ).values_of_each_frame(REQUEST_BYTES)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert "failure" not in reported, reported["failure"]

    assert reported["pictures"] == PICTURES_COUNTED
    # A single video frame landing on the still scene changes the pictures at most once.
    assert reported["changes_in_the_final_stretch"] >= CHANGES_OF_A_VIDEO_STILL_PLAYING, (
        f"the card shows the video's frames as they play, over a still scene, through the last "
        f"{PICTURES_OF_THE_FINAL_STRETCH} pictures counted: {reported}"
    )
    later = counts[-LATER_FRAMES_ASKING_NOTHING_ELSE:]
    assert requests_past_those_for_new_pool_slots(later) == [], (
        f"a later frame asked the engine something over the node's socket while the video played: {later}"
    )


def test_face_points_arriving_each_tick_are_imported_asking_the_engine_nothing(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory = tmp_path / "face-points"
    run = write_a_one_comp_project_of_a_suite_comp_function(
        project_directory, the_stand_in_scene_with_face_points_arriving
    )
    write_the_stand_in_scene_seen_from_a_still_camera(project_directory)
    tatolabd = start_tatolabd_running_project(run)
    project_id = tatolabd.await_the_latest_project_loaded()
    local_api = tatolabd.local_api_client()
    from_the_first = SceneRenderFramesRecorded(local_api, project_id)
    reported = tatolabd.await_marker(DIFFERING_PICTURES_MARKER, timeout=PICTURES_REPORTED_TIMEOUT_SECONDS)
    await_every_surface_kernel(tatolabd, PICTURES_REPORTED_TIMEOUT_SECONDS)
    from_the_first.stop()
    later_frames = a_recording_of_frames(
        local_api, project_id, SETTLING_FRAMES + LATER_FRAMES_ASKING_NOTHING_ELSE
    )
    declarations = later_frames.values_of_each_frame(DECLARATIONS)[-1]
    counts = [
        *from_the_first.values_of_each_frame(REQUEST_BYTES),
        *later_frames.values_of_each_frame(REQUEST_BYTES),
    ]
    drawn_over = later_frames.values_of_each_frame(FACE_POINTS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert "failure" not in reported, reported["failure"]

    assert reported["pictures"] == PICTURES_COUNTED
    later = counts[-LATER_FRAMES_ASKING_NOTHING_ELSE:]
    assert requests_past_those_for_new_pool_slots(later) == [], (
        f"a later frame asked the engine something over the node's socket as face points arrived: {later}"
    )
    assert declarations <= 1 + KERNELS_BUILT_OFF_THE_FRAME, (
        f"the program was declared {declarations} times over the whole run"
    )
    # Each kernel with rested values built in is asked for in a frame of its own.
    asked_for = tatolabd.stderr_text.count(A_KERNEL_OF_RESTED_VALUES_ASKED_FOR)
    assert len(requests_past_those_for_new_pool_slots(counts[1:])) <= KERNELS_BUILT_OFF_THE_FRAME + asked_for, (
        "past the first frame, the program is declared again at most once for each kernel built off "
        f"the frame, as it is taken up, and never as points first arrive: {counts}, {asked_for} of "
        "them asking for a kernel"
    )
    assert drawn_over[-LATER_FRAMES_ASKING_NOTHING_ELSE:] == [FACE_POINT_COUNT] * LATER_FRAMES_ASKING_NOTHING_ELSE, (
        f"each later frame drew its live faces over the {FACE_POINT_COUNT} points imported: {drawn_over}"
    )


#: The frames measured, past `SETTLING_FRAMES`.
MEASURED_FRAMES = 120
#: Longest the 50 materials' kernels may take.
ORBITING_KERNELS_TIMEOUT_SECONDS = 900.0


def test_fifty_materials_seen_from_an_orbiting_camera_run_each_frame_from_one_declaration(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory = tmp_path / "fifty-materials-orbiting"
    run = write_a_one_comp_project_of_a_suite_comp_function(
        project_directory, the_fifty_materials_from_an_orbiting_camera
    )
    write_the_virtual_set(project_directory)
    tatolabd = start_tatolabd_running_project(run)
    await_every_surface_kernel(tatolabd, ORBITING_KERNELS_TIMEOUT_SECONDS)
    frames = a_recording_of_frames(
        tatolabd.local_api_client(), tatolabd.await_the_latest_project_loaded(), SETTLING_FRAMES + MEASURED_FRAMES
    )
    measured = slice(SETTLING_FRAMES, SETTLING_FRAMES + MEASURED_FRAMES)
    counts = frames.values_of_each_frame(REQUEST_BYTES)[measured]
    epochs = frames.values_of_each_frame(DECLARATIONS)[measured]
    value_bytes = set(frames.values_of_each_frame(VALUE_BYTES)[measured])
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert SURFACES_DRAWN_MATTE.search(tatolabd.stderr_text) is None, (
        "every Preview Surface is drawn through its MaterialX shader"
    )
    assert "Scene Render declares its frame program again" not in tatolabd.stderr_text
    assert requests_past_those_of_a_moving_camera(counts) == [], (
        f"a frame of the orbiting camera asked the engine something over the node's socket, as "
        f"declaring the program again does: {counts}"
    )
    assert len(set(epochs)) == 1, f"the program was declared again while the camera moved: {epochs}"
    assert len(value_bytes) == 1, f"every frame lays out its per-frame values alike: {value_bytes}"
    assert max(value_bytes) <= ARENA_BYTES_FOR_VALUES, f"the per-frame values fit the arena: {value_bytes}"
