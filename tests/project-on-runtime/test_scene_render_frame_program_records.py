# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The frames a Scene Render frame program's runtime test measures follow its every Preview
Surface's MaterialX kernel being ready, never only some of them."""

from scene_render_frame_program_records import frames_since_every_preview_surface_kernel_is_ready

GENERATED = "Scene Render generated the MaterialX shader of a Preview Surface reading its color in 40 ms"
READY = (
    "Scene Render draws Preview Surfaces reading its color through their MaterialX shader, its kernel "
    "ready 1200 ms after it was asked for"
)
A_FRAME = "Scene Render drew a frame whole_frame_ms=16.0 bytes_of_the_requests_the_engine_read_from_this_helper=1024"


def test_no_frame_counts_until_every_generated_shader_s_kernel_is_ready():
    assert frames_since_every_preview_surface_kernel_is_ready([A_FRAME, A_FRAME]) == [], "no shader generated yet"
    one_of_two = [GENERATED, GENERATED, READY, A_FRAME, A_FRAME]
    assert frames_since_every_preview_surface_kernel_is_ready(one_of_two) == [], "one kernel of two is ready"
    both = [GENERATED, GENERATED, READY, A_FRAME, READY, A_FRAME, A_FRAME]
    assert frames_since_every_preview_surface_kernel_is_ready(both) == [A_FRAME, A_FRAME], (
        "the frames after the last of them"
    )
