# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The frames a Scene Render frame program's runtime test measures follow its every Preview
Surface's MaterialX kernel being ready, never only some of them."""

from scene_render_frame_program_records import (
    PREVIEW_SURFACES_IN_THEIR_OWN_SHADING,
    frames_since_every_preview_surface_kernel_is_ready,
    why_the_measured_frames_cannot_come,
)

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


class _ProcessExitedWith:
    """A stand-in for the runtime's process that has exited with `status`, or runs on for `None`."""

    def __init__(self, status: "int | None") -> None:
        self.status = status

    def poll(self) -> "int | None":
        return self.status


def test_the_wait_for_the_measured_frames_ends_once_the_runtime_has_exited():
    refusal = why_the_measured_frames_cannot_come(
        _ProcessExitedWith(1), stderr_text=A_FRAME, recent_stderr=lambda: "the runtime's last words"
    )
    assert refusal is not None, "the wait goes on for a runtime that has exited"
    assert "exited with status 1" in refusal, refusal
    assert "the runtime's last words" in refusal, refusal


def test_the_wait_for_the_measured_frames_ends_once_preview_surfaces_fall_back_to_scene_render_shading():
    refusal = why_the_measured_frames_cannot_come(
        _ProcessExitedWith(None),
        stderr_text=f"{PREVIEW_SURFACES_IN_THEIR_OWN_SHADING}: no MaterialX",
        recent_stderr=lambda: "the fallback line",
    )
    assert refusal is not None and "the fallback line" in refusal, refusal


def test_the_wait_for_the_measured_frames_goes_on_while_the_runtime_runs_and_draws_through_materialx():
    assert (
        why_the_measured_frames_cannot_come(
            _ProcessExitedWith(None), stderr_text=A_FRAME, recent_stderr=lambda: "unused"
        )
        is None
    )
