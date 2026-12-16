# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render declares its frame once as a frame program and runs every later frame from what
that frame changes, which reaches the engine through shared memory: no frame asks the engine
anything over the node's socket.

Each frame Scene Render records says how many bytes of requests the engine has read from the
node's socket. On the stepped stand-in scene, its camera moving through its time samples, that
count holds over the run's later frames while every picture is the one
`scene_render_stepped_picture_hashes.json` records for the device. And Scene Render resized while
it plays, its camera standing still, draws its new size with no request: its picture at the new
size is the one a Scene Render started at that size draws, and the count holds across the resize.
A video playing into a camera card of the scene lands each of its frames with no request either,
while the pictures show it, and so do new face points arriving each tick. And the virtual set
with 50 cubes of Preview Surfaces of their own, its camera orbiting, which changes the values
of every material's draw each frame, runs frame after frame from one declaration of its program:
its epoch holds, and so does the count.
"""

import json
import re
import time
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
    STEADY_PICTURE_MARKER,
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
from scene_render_stepped_probes import PICTURES_HASHED
from scene_render_stepped_projects import the_stand_in_scene_drawn_on_a_stepped_clock
from scene_render_stepped_stand_in_scene import write_the_stand_in_scene
from test_moq_gateway_nodes import set_input_values_while_playing
from test_scene_render_stepped_pictures import RECORDED_HASHES, SELECTED_DEVICE_LOG_LINE, host_cpu_model

pytestmark = pytest.mark.requires_gpu

PICTURES_REPORTED_TIMEOUT_SECONDS = 600.0
#: The count each frame's record carries of the bytes of requests the engine read from the node.
REQUEST_BYTES_IN_A_RECORD = re.compile(
    r"Scene Render drew a frame .*?\bbytes_of_the_requests_the_engine_read_from_this_helper=(\d+)"
)
#: The fewest pictures of the final stretch a video still playing into a camera card changes:
#: more than the one change a single frame landing and then holding makes.
CHANGES_OF_A_VIDEO_STILL_PLAYING = 3
#: The later frames of a run whose records must all carry one count: a declaration the frame
#: program takes up once a kernel built off the frame is ready lands before them.
LATER_FRAMES_HOLDING_ONE_COUNT = 30


#: The count each frame's record carries of the face points it drew its live faces over.
FACE_POINTS_IN_A_RECORD = re.compile(r"Scene Render drew a frame .*?\bface_point_count=(\d+)")


def face_point_counts_of_each_frame(stderr_lines: "list[str]") -> "list[int]":
    """The face point count each Scene Render frame recorded in `stderr_lines`, in order."""
    return [int(found.group(1)) for line in stderr_lines if (found := FACE_POINTS_IN_A_RECORD.search(line))]


def counts_past(baseline: int, counts: "list[int]") -> "list[int]":
    """Each of `counts`, cumulative counts of request bytes, past `baseline`, the count before
    them: a request made since, even one made before the first of them was recorded."""
    return [count for count in counts if count != baseline]


def test_a_request_made_before_the_first_count_after_it_is_counted_past_the_count_before():
    assert counts_past(100, [108, 108, 108]) == [108, 108, 108]
    assert counts_past(100, [100, 100]) == []


def request_bytes_of_each_frame(stderr_lines: "list[str]") -> "list[int]":
    """The count of request bytes each Scene Render frame recorded in `stderr_lines`, in order."""
    return [int(found.group(1)) for line in stderr_lines if (found := REQUEST_BYTES_IN_A_RECORD.search(line))]


def test_the_frames_after_the_first_ask_the_engine_nothing_while_each_picture_is_the_recorded_one(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    project_directory = tmp_path / "stepped"
    run = write_a_one_comp_project_of_a_suite_comp_function(
        project_directory, the_stand_in_scene_drawn_on_a_stepped_clock
    )
    write_the_stand_in_scene(project_directory)
    tatolabd = start_tatolabd_running_project(run)
    reported = tatolabd.await_marker("PROBE_RESULT", timeout=PICTURES_REPORTED_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert "failure" not in reported, reported["failure"]

    counts = request_bytes_of_each_frame(tatolabd.stderr_text.splitlines())
    assert len(counts) >= PICTURES_HASHED, f"Scene Render recorded {len(counts)} frames"
    later = counts[-LATER_FRAMES_HOLDING_ONE_COUNT:]
    assert len(set(later)) == 1, (
        f"a later frame asked the engine something over the node's socket: {later}"
    )
    assert len(set(counts[1:])) <= 2, (
        "past the first frame, the program is declared again at most once, as a kernel built off "
        f"the frame is taken up: {counts}"
    )

    (device,) = set(SELECTED_DEVICE_LOG_LINE.findall(tatolabd.stderr_text))
    pictures = reported["pictures"]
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


def steady_pictures_of(tatolabd: TatolabdUnderTest, count: int) -> "list[dict]":
    """The first `count` steady pictures `tatolabd`'s project reported, failing on a failure."""
    pictures = [
        tatolabd.await_marker(STEADY_PICTURE_MARKER, timeout=PICTURES_REPORTED_TIMEOUT_SECONDS, occurrence=occurrence)
        for occurrence in range(1, count + 1)
    ]
    for picture in pictures:
        assert "failure" not in picture, picture["failure"]
    return pictures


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
    (first,) = steady_pictures_of(tatolabd, 1)
    held_steady_at = len(tatolabd.stderr_text.splitlines())
    before_the_resize = request_bytes_of_each_frame(tatolabd.stderr_text.splitlines()[:held_steady_at])
    set_input_values_while_playing(
        tatolabd.local_api_client(), project_id, [("scene_render", "width", RESIZED_WIDTH)]
    )
    _, resized = steady_pictures_of(tatolabd, 2)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert resized["shape"] == [HEIGHT, RESIZED_WIDTH, 4] and resized["shape"] != first["shape"]
    across_the_resize = request_bytes_of_each_frame(tatolabd.stderr_text.splitlines()[held_steady_at:])
    assert before_the_resize, "Scene Render recorded its frames before the resize"
    assert len(across_the_resize) > 2, "Scene Render recorded its frames across the resize"
    asked = counts_past(before_the_resize[-1], across_the_resize)
    assert asked == [], (
        f"a frame asked the engine something over the node's socket across the resize, past the "
        f"{before_the_resize[-1]} bytes before it: {asked}"
    )

    started_directory = tmp_path / "started-at-the-resized-width"
    run = write_a_one_comp_project_of_a_suite_comp_function(
        started_directory, the_stand_in_scene_held_steady_at_the_resized_width
    )
    write_the_stand_in_scene_seen_from_a_still_camera(started_directory)
    tatolabd = start_tatolabd_running_project(run)
    (started_at_it,) = steady_pictures_of(tatolabd, 1)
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
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert "failure" not in reported, reported["failure"]

    assert reported["pictures"] == PICTURES_COUNTED
    # A single video frame landing on the still scene changes the pictures at most once.
    assert reported["changes_in_the_final_stretch"] >= CHANGES_OF_A_VIDEO_STILL_PLAYING, (
        f"the card shows the video's frames as they play, over a still scene, through the last "
        f"{PICTURES_OF_THE_FINAL_STRETCH} pictures counted: {reported}"
    )
    counts = request_bytes_of_each_frame(tatolabd.stderr_text.splitlines())
    later = counts[-LATER_FRAMES_HOLDING_ONE_COUNT:]
    assert len(later) == LATER_FRAMES_HOLDING_ONE_COUNT, f"Scene Render recorded {len(counts)} frames"
    assert len(set(later)) == 1, (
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
    reported = tatolabd.await_marker(DIFFERING_PICTURES_MARKER, timeout=PICTURES_REPORTED_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert "failure" not in reported, reported["failure"]

    assert reported["pictures"] == PICTURES_COUNTED
    counts = request_bytes_of_each_frame(tatolabd.stderr_text.splitlines())
    later = counts[-LATER_FRAMES_HOLDING_ONE_COUNT:]
    assert len(later) == LATER_FRAMES_HOLDING_ONE_COUNT, f"Scene Render recorded {len(counts)} frames"
    assert len(set(later)) == 1, (
        f"a later frame asked the engine something over the node's socket as face points arrived: {later}"
    )
    assert len(set(counts[1:])) <= 2, (
        "past the first frame, the program is declared again at most once, as a kernel built off the "
        f"frame is taken up, and never as points first arrive: {counts}"
    )
    drawn_over = face_point_counts_of_each_frame(tatolabd.stderr_text.splitlines())
    assert drawn_over[-LATER_FRAMES_HOLDING_ONE_COUNT:] == [FACE_POINT_COUNT] * LATER_FRAMES_HOLDING_ONE_COUNT, (
        f"each later frame drew its live faces over the {FACE_POINT_COUNT} points imported: {drawn_over}"
    )


#: The epoch of the frame program each frame's record says it ran.
EPOCH_IN_A_RECORD = re.compile(r"Scene Render drew a frame .*?\bframe_program_epoch=(\d+)")
#: The bytes of per-frame values each frame's record says its program lays out in its arena.
VALUE_BYTES_IN_A_RECORD = re.compile(r"Scene Render drew a frame .*?\bframe_program_value_bytes=(\d+)")
#: The bytes of a delta's arena the per-frame values may take: 16 KiB, short of 1 KiB for the
#: selectors after them.
ARENA_BYTES_FOR_VALUES = 15 * 1024
#: A line Scene Render writes as the kernel of a Preview Surface's MaterialX shader is ready.
A_MATERIALX_KERNEL_READY = "through their MaterialX shader, its kernel ready"
#: The frames after the last MaterialX kernel is ready before the measured ones, for the
#: declaration that takes it up, and the frames measured.
SETTLING_FRAMES, MEASURED_FRAMES = 30, 120
#: Longest the 50 materials' kernels and the measured frames may take.
ORBITING_FRAMES_TIMEOUT_SECONDS = 900.0


def frames_since_the_last_kernel_ready(stderr_lines: "list[str]") -> "list[str]":
    """The records of Scene Render's frames after the last line saying a MaterialX kernel is
    ready, or after the first line where none is yet."""
    readied = [index for index, line in enumerate(stderr_lines) if A_MATERIALX_KERNEL_READY in line]
    since = stderr_lines[readied[-1] + 1 :] if readied else []
    return [line for line in since if REQUEST_BYTES_IN_A_RECORD.search(line)]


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
    tatolabd.await_stderr_containing(A_MATERIALX_KERNEL_READY, timeout=ORBITING_FRAMES_TIMEOUT_SECONDS)
    deadline = time.monotonic() + ORBITING_FRAMES_TIMEOUT_SECONDS
    while len(frames_since_the_last_kernel_ready(tatolabd.stderr_text.splitlines())) < SETTLING_FRAMES + MEASURED_FRAMES:
        assert time.monotonic() < deadline, (
            f"Scene Render did not draw {SETTLING_FRAMES + MEASURED_FRAMES} frames after its last "
            f"MaterialX kernel was ready within {ORBITING_FRAMES_TIMEOUT_SECONDS}s"
        )
        time.sleep(1.0)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    records = frames_since_the_last_kernel_ready(tatolabd.stderr_text.splitlines())[SETTLING_FRAMES:]
    measured = records[:MEASURED_FRAMES]
    assert "Scene Render declares its frame program again each frame" not in tatolabd.stderr_text
    counts = request_bytes_of_each_frame(measured)
    assert len(set(counts)) == 1, (
        f"a frame of the orbiting camera asked the engine something over the node's socket, as "
        f"declaring the program again does: {counts}"
    )
    epochs = [int(found.group(1)) for line in measured if (found := EPOCH_IN_A_RECORD.search(line))]
    assert len(epochs) == MEASURED_FRAMES, f"{len(epochs)} of {MEASURED_FRAMES} records name their epoch"
    assert len(set(epochs)) == 1, f"the program was declared again while the camera moved: {epochs}"
    value_bytes = {int(found.group(1)) for line in measured if (found := VALUE_BYTES_IN_A_RECORD.search(line))}
    assert len(value_bytes) == 1, f"every frame lays out its per-frame values alike: {value_bytes}"
    assert max(value_bytes) <= ARENA_BYTES_FOR_VALUES, f"the per-frame values fit the arena: {value_bytes}"
