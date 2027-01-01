# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a Scene Render frame program's runtime tests make of the bytes of requests its frames ask the
engine, and of the lines of standard error saying how its surfaces' MaterialX kernels came to be
ready and taken up."""

import json
import re
from collections.abc import Callable
from itertools import combinations_with_replacement, pairwise
from typing import Protocol

from runtime_process_under_test import NOT_A_MARKER_LINE, MarkerLineParser
from scene_render_frame_program_probes import STEADY_PICTURE_MARKER
from tatolab.scene import SceneRender

#: The bytes of the request a node sends the first time it is handed a slot of an output pool, its
#: length prefix included: every pool is named by 32 hex digits, so each such request is this long.
NEW_POOL_SLOT_REQUEST_BYTES = 4 + len(
    json.dumps({"op": "claim_table_of_gpu_pool", "pool": "0" * 32}, separators=(",", ":"))
)
#: The most output pools a Scene Render frame is handed a new slot of: one for each output it
#: declares, every one of them a picture.
OUTPUT_POOLS_OF_A_FRAME = sum(member.form == "output_pin" for member in SceneRender.members)
#: The most frames of a run handed a new slot, past the slots a pool grew to on any run here and
#: short of every frame of the shortest stretch a test looks at.
FRAMES_HANDED_A_NEW_SLOT = 24
#: The bytes of the request writing the ranges of the meshes a view may see again, its length prefix
#: included, by how many digits the ranges' own bytes take.
RANGES_IN_VIEW_REQUEST_BYTES = [
    4
    + len(
        json.dumps(
            {
                "rpc": "escalate_request",
                "request_id": "0" * 36,
                "op": "refill_geometry_buffer",
                "surface_id": "0" * 36,
                "staging_surface_id": "0" * 36,
                "byte_offset": "0",
                "byte_count": "0" * digits,
            },
            separators=(",", ":"),
        )
    )
    for digits in range(1, 8)
]
#: The index buffers whose ranges one view writes: the drawing's own and its surfaces'.
INDEX_BUFFERS_WITH_RANGES = 2
#: The largest share of a moving camera's frames that write the ranges again, as one bringing a mesh
#: not yet among them into view does, or leaving many of them out of it.
FRAMES_WRITING_RANGES_IN_VIEW = 0.125
#: The start of a line Scene Render writes as it asks for the kernel of a MaterialX shader.
A_MATERIALX_SHADER_GENERATED = "Scene Render generated the MaterialX shader of "
#: A line Scene Render writes as the kernel of a MaterialX shader is ready.
A_MATERIALX_KERNEL_READY = "through their MaterialX shader, its kernel ready"
#: What a line Scene Render writes as it asks for a kernel with the values of materials that rested
#: built in holds, a few seconds after the kernels reading those values are ready.
A_KERNEL_OF_RESTED_VALUES_ASKED_FOR = "which rested, into the shader of "
#: What a line Scene Render writes as it takes up those asked for, all at once, holds.
KERNELS_OF_RESTED_VALUES_TAKEN_UP = " kernels of what rested, "
#: A line Scene Render writes as it draws surfaces matte rather than through their MaterialX shader.
SURFACES_DRAWN_MATTE = re.compile(r"Scene Render draws the [^\n]* matte: ")

#: The steady pictures reported after the last kernel is ready that may be of pictures drawn before
#: it: the picture's node reads them after Scene Render says so. Two reports cover a node up to 16
#: pictures behind, one report being of 8 pictures in a row.
STEADY_PICTURES_THAT_MAY_BE_FROM_BEFORE = 2

#: The bytes a frame writing the ranges of one index buffer or more asks, handed new pool slots or not.
_BYTES_WRITING_RANGES_IN_VIEW = {
    slots * NEW_POOL_SLOT_REQUEST_BYTES + sum(ranges)
    for slots in range(OUTPUT_POOLS_OF_A_FRAME + 1)
    for buffers in range(1, INDEX_BUFFERS_WITH_RANGES + 1)
    for ranges in combinations_with_replacement(RANGES_IN_VIEW_REQUEST_BYTES, buffers)
}


def requests_past_those_for_new_pool_slots(counts: "list[int]") -> "list[int]":
    """The bytes each frame after the first of `counts`, cumulative counts of request bytes, asked
    the engine beyond the one request each slot new to the node costs. All that was asked is
    returned once more frames were handed a new slot than a pool's growth accounts for."""
    asked = [count - before for before, count in pairwise(counts) if count != before]
    past_new_slots = [
        size
        for size in asked
        if size % NEW_POOL_SLOT_REQUEST_BYTES or size > OUTPUT_POOLS_OF_A_FRAME * NEW_POOL_SLOT_REQUEST_BYTES
    ]
    if len(asked) - len(past_new_slots) > FRAMES_HANDED_A_NEW_SLOT:
        return asked
    return past_new_slots


def requests_past_those_of_a_moving_camera(counts: "list[int]") -> "list[int]":
    """What `requests_past_those_for_new_pool_slots` returns of `counts`, but for the requests
    writing the ranges of the meshes in view again as what the camera sees changes. All that was
    asked is returned once more frames wrote them than a camera moving through a scene accounts for."""
    past_new_slots = requests_past_those_for_new_pool_slots(counts)
    past_the_ranges = [size for size in past_new_slots if size not in _BYTES_WRITING_RANGES_IN_VIEW]
    if len(past_new_slots) - len(past_the_ranges) > FRAMES_WRITING_RANGES_IN_VIEW * len(counts):
        return past_new_slots
    return past_the_ranges


def lines_since_every_surface_kernel_is_taken_up(stderr_lines: "list[str]") -> "list[str] | None":
    """The lines after the last declaration of the frame that takes up a kernel of the surfaces.

    Scene Render says that the kernel of each Preview Surface shader it generated is ready, and, once
    their values have rested, that it takes up the kernels they are built into, in place of those.
    `None` while either is still to come, or before any shader is generated."""
    generated = sum(A_MATERIALX_SHADER_GENERATED in line for line in stderr_lines)
    readied = [index for index, line in enumerate(stderr_lines) if A_MATERIALX_KERNEL_READY in line]
    asked_for = [index for index, line in enumerate(stderr_lines) if A_KERNEL_OF_RESTED_VALUES_ASKED_FOR in line]
    taken_up = [index for index, line in enumerate(stderr_lines) if KERNELS_OF_RESTED_VALUES_TAKEN_UP in line]
    if generated == 0 or len(readied) < generated:
        return None
    if not asked_for or not taken_up or taken_up[-1] < max(readied[-1], asked_for[-1]):
        return None
    return stderr_lines[taken_up[-1] + 1 :]


def steady_pictures_drawn_through_every_surface_kernel(stderr_lines: "list[str]") -> "list[dict]":
    """The steady pictures reported among `lines_since_every_surface_kernel_is_taken_up`,
    past those that may be of pictures drawn before."""
    steady = MarkerLineParser(STEADY_PICTURE_MARKER)
    payloads = map(steady.payload_of, lines_since_every_surface_kernel_is_taken_up(stderr_lines) or [])
    pictures = [payload for payload in payloads if payload is not NOT_A_MARKER_LINE]
    return pictures[STEADY_PICTURES_THAT_MAY_BE_FROM_BEFORE:]


class PolledProcess(Protocol):
    """A process whose exit status is read without waiting: `None` while it runs."""

    def poll(self) -> "int | None": ...


def why_the_measured_frames_cannot_come(
    process: PolledProcess, stderr_text: str, recent_stderr: "Callable[[], str]"
) -> "str | None":
    """Why a wait for the frames measured after every surface's kernel is taken up can end
    without them: the runtime exited, or Scene Render drew surfaces matte, each named with the tail
    of standard error `recent_stderr` reads; `None` while they may come."""
    exit_status = process.poll()
    if exit_status is not None:
        return (
            f"tatolabd exited with status {exit_status} before Scene Render drew the measured "
            f"frames; standard error:\n{recent_stderr()}"
        )
    if SURFACES_DRAWN_MATTE.search(stderr_text):
        return (
            "Scene Render drew surfaces matte rather than through their MaterialX shaders; "
            f"standard error:\n{recent_stderr()}"
        )
    return None
