# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The frames a Scene Render frame program's runtime test measures follow its taking up every
kernel of its surfaces, never only some of them."""

import json

from scene_render_frame_program_probes import STEADY_PICTURE_MARKER
from scene_render_frame_program_records import (
    FRAMES_HANDED_A_NEW_SLOT,
    NEW_POOL_SLOT_REQUEST_BYTES,
    OUTPUT_POOLS_OF_A_FRAME,
    RANGES_IN_VIEW_REQUEST_BYTES,
    lines_since_every_surface_kernel_is_taken_up,
    requests_past_those_for_new_pool_slots,
    requests_past_those_of_a_moving_camera,
    steady_pictures_drawn_through_every_surface_kernel,
    why_the_measured_frames_cannot_come,
)
from tatolab.scene.preview_surface_materialx import SurfaceShape, TextureFed
from tatolab.scene.scene_render_surface_shaders import SurfaceKind

SURFACES_READING_THEIR_COLOR = SurfaceKind(
    SurfaceShape((TextureFed("diffuseColor", "rgb", True),), "UsdPreviewSurface", glass=False), see_through=False
).named
GENERATED = f"Scene Render generated the MaterialX shader of {SURFACES_READING_THEIR_COLOR} in 40 ms"
READY = (
    f"Scene Render draws {SURFACES_READING_THEIR_COLOR} through their MaterialX shader, its kernel "
    "ready 1200 ms after it was asked for"
)
ASKED_FOR = f"Scene Render builds the values of /World/Looks/Red, which rested, into the shader of {SURFACES_READING_THEIR_COLOR}"
TAKEN_UP = "Scene Render draws with 1 kernels of what rested, the last in use 0.4 s after the first was asked for"
MATTE = f"Scene Render draws {SURFACES_READING_THEIR_COLOR} matte: no MaterialX"
A_LINE = "a line saying nothing of a kernel"


def test_no_kernel_is_taken_for_the_last_until_every_generated_shader_s_is_ready_and_what_rested_is_built_in():
    def since(lines: "list[str]") -> "list[str] | None":
        return lines_since_every_surface_kernel_is_taken_up(lines)

    assert since([A_LINE, A_LINE]) is None, "no shader generated yet"
    assert since([GENERATED, GENERATED, READY, ASKED_FOR, TAKEN_UP]) is None, "one kernel of two is ready"
    both = [GENERATED, GENERATED, READY, A_LINE, READY]
    assert since([*both, A_LINE]) is None, "no value has rested yet"
    assert since([*both, ASKED_FOR, A_LINE]) is None, "what rested is still being built in"
    assert since([*both, ASKED_FOR, TAKEN_UP]) == []
    assert since([*both, ASKED_FOR, TAKEN_UP, A_LINE]) == [A_LINE], "those after the last of them"
    assert since([*both, ASKED_FOR, TAKEN_UP, ASKED_FOR, A_LINE]) is None, "another rested later"


def a_steady_picture(sha256: str) -> str:
    return f"MARKER:{STEADY_PICTURE_MARKER} " + json.dumps({"sha256": sha256}) + " node_run_id=1"


def test_a_steady_picture_drawn_matte_is_never_taken_for_one_drawn_through_the_kernels():
    matte, drawn = a_steady_picture("matte"), a_steady_picture("drawn through its shader")
    lines = [matte, GENERATED, matte, READY, matte, ASKED_FOR, matte, TAKEN_UP, matte]
    assert steady_pictures_drawn_through_every_surface_kernel(lines) == []
    assert steady_pictures_drawn_through_every_surface_kernel([*lines, A_LINE, drawn, drawn]) == [
        {"sha256": "drawn through its shader"}
    ]


def test_new_pool_slots_are_told_apart_from_what_else_a_frame_asks():
    one_slot = 78
    three_pools_new_slots = [483026 + 3 * one_slot * frame for frame in range(11)]
    assert requests_past_those_for_new_pool_slots([*three_pools_new_slots, three_pools_new_slots[-1]]) == []
    assert requests_past_those_for_new_pool_slots([450133, 450133 + 22254, 450133 + 22254 + one_slot]) == [22254]


def test_a_frame_handed_a_new_slot_of_every_output_s_pool_asks_nothing_else():
    a_slot_of_each = OUTPUT_POOLS_OF_A_FRAME * NEW_POOL_SLOT_REQUEST_BYTES
    assert requests_past_those_for_new_pool_slots([483026, 483026 + a_slot_of_each]) == []
    one_more = a_slot_of_each + NEW_POOL_SLOT_REQUEST_BYTES
    assert requests_past_those_for_new_pool_slots([483026, 483026 + one_more]) == [one_more]


def test_a_request_every_frame_is_never_taken_for_new_pool_slots():
    every_frame = [78 * frame for frame in range(FRAMES_HANDED_A_NEW_SLOT + 2)]
    assert requests_past_those_for_new_pool_slots(every_frame) == [78] * (FRAMES_HANDED_A_NEW_SLOT + 1)


def test_a_moving_camera_s_frame_may_write_the_ranges_of_the_meshes_come_into_view():
    ranges = RANGES_IN_VIEW_REQUEST_BYTES[2]
    still, both = [1000] * 20, 1000 + 2 * ranges + NEW_POOL_SLOT_REQUEST_BYTES
    assert requests_past_those_of_a_moving_camera([*still, 1000 + ranges]) == []
    assert requests_past_those_of_a_moving_camera([*still, both]) == [], "both buffers' ranges beside a new slot"
    assert requests_past_those_of_a_moving_camera([*still, both, both + 22254]) == [22254]


def test_ranges_written_every_frame_are_never_taken_for_meshes_come_into_view():
    ranges = RANGES_IN_VIEW_REQUEST_BYTES[2]
    assert requests_past_those_of_a_moving_camera([ranges * frame for frame in range(21)]) == [ranges] * 20


class _ProcessExitedWith:
    """A stand-in for the runtime's process that has exited with `status`, or runs on for `None`."""

    def __init__(self, status: "int | None") -> None:
        self.status = status

    def poll(self) -> "int | None":
        return self.status


def test_the_wait_for_the_measured_frames_ends_once_the_runtime_has_exited():
    refusal = why_the_measured_frames_cannot_come(
        _ProcessExitedWith(1), stderr_text=A_LINE, recent_stderr=lambda: "the runtime's last words"
    )
    assert refusal is not None, "the wait goes on for a runtime that has exited"
    assert "exited with status 1" in refusal, refusal
    assert "the runtime's last words" in refusal, refusal


def test_the_wait_for_the_measured_frames_ends_once_surfaces_are_drawn_matte():
    refusal = why_the_measured_frames_cannot_come(
        _ProcessExitedWith(None),
        stderr_text=f"{READY}\n{MATTE}",
        recent_stderr=lambda: "the fallback line",
    )
    assert refusal is not None and "the fallback line" in refusal, refusal


def test_the_wait_for_the_measured_frames_goes_on_while_the_runtime_runs_and_draws_through_materialx():
    assert (
        why_the_measured_frames_cannot_come(
            _ProcessExitedWith(None), stderr_text=f"{READY}\n{A_LINE}", recent_stderr=lambda: "unused"
        )
        is None
    )
