# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a Scene Render frame program's runtime tests read out of a run's standard error: the lines
each frame records, and those saying how its Preview Surfaces' MaterialX kernels came to be
ready."""

import json
import re
from collections.abc import Callable
from itertools import pairwise
from typing import Protocol

from tatolab.scene import SceneRender

#: The count each frame's record carries of the bytes of requests the engine read from the node.
REQUEST_BYTES_IN_A_RECORD = re.compile(
    r"Scene Render drew a frame .*?\bbytes_of_the_requests_the_engine_read_from_this_helper=(\d+)"
)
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
#: A line Scene Render writes as it asks for the kernel of a Preview Surface's MaterialX shader.
A_PREVIEW_SURFACE_SHADER_GENERATED = "Scene Render generated the MaterialX shader of a Preview Surface"
#: A line Scene Render writes as the kernel of a Preview Surface's MaterialX shader is ready.
A_MATERIALX_KERNEL_READY = "through their MaterialX shader, its kernel ready"
#: The start of a line Scene Render writes as it draws its Preview Surfaces in its own shading
#: rather than through MaterialX.
PREVIEW_SURFACES_IN_THEIR_OWN_SHADING = "Scene Render draws its Preview Surfaces in its own shading"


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


def frames_since_every_preview_surface_kernel_is_ready(stderr_lines: "list[str]") -> "list[str]":
    """The records of Scene Render's frames after the kernel of every Preview Surface shader it
    generated is ready, a line saying so for each shader generated; none while a shader's kernel
    is still to be ready, or before any shader is generated."""
    generated = sum(A_PREVIEW_SURFACE_SHADER_GENERATED in line for line in stderr_lines)
    readied = [index for index, line in enumerate(stderr_lines) if A_MATERIALX_KERNEL_READY in line]
    if generated == 0 or len(readied) < generated:
        return []
    return [line for line in stderr_lines[readied[-1] + 1 :] if REQUEST_BYTES_IN_A_RECORD.search(line)]


class PolledProcess(Protocol):
    """A process whose exit status is read without waiting: `None` while it runs."""

    def poll(self) -> "int | None": ...


def why_the_measured_frames_cannot_come(
    process: PolledProcess, stderr_text: str, recent_stderr: "Callable[[], str]"
) -> "str | None":
    """Why a wait for the frames measured after every Preview Surface's kernel is ready can end
    without them: the runtime exited, or Scene Render drew its Preview Surfaces in its own shading,
    each named with the tail of standard error `recent_stderr` reads; `None` while they may come."""
    exit_status = process.poll()
    if exit_status is not None:
        return (
            f"tatolabd exited with status {exit_status} before Scene Render drew the measured "
            f"frames; standard error:\n{recent_stderr()}"
        )
    if PREVIEW_SURFACES_IN_THEIR_OWN_SHADING in stderr_text:
        return (
            "Scene Render drew its Preview Surfaces in its own shading rather than through their "
            f"MaterialX shaders; standard error:\n{recent_stderr()}"
        )
    return None
