# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The time each of Scene Render's frames is for, and the timings it reports for the frame."""

from __future__ import annotations

from typing import Any

from tatolab.sdk import RuntimeContextLimitedAccess, performance

from .scene_render_frame_passes import GPU_WAIT_TIMING


SCENE_RENDER_TIMED_PARTS = (
    "take_up",
    "cards",
    "view and index buffer",
    "frame passes",
    "other cameras",
    "editor view",
    GPU_WAIT_TIMING,
)
"""The parts of a frame Scene Render reports a timing for, beside `whole frame`: taking up a
changed scene, taking up the cards' pictures, placing the instanced objects' copies and laying
out the view and its index buffer and taking this frame's targets, drawing the frame's passes in
one submission as the CPU waits on it, drawing the cameras of `more_cameras` after the node's own, whose
passes are in a submission each, drawing the editor view, and how long the submission of the node's own
camera waited on the GPU."""


def time_the_frame_is_for(ctx: RuntimeContextLimitedAccess) -> int:
    """The project time a frame's pictures are stamped with: its tick's, however late the run
    started, as the scene is drawn as it is at that tick."""
    return ctx.time if ctx.tick is None else ctx.tick.time_ns


def report_how_the_frame_was_handed_over(
    frame: Any,
    pass_list_ms: float,
    *,
    declarations: "int | None",
    value_bytes: "int | None",
    face_point_count: int,
    time_code: "float | None",
) -> None:
    """Report what a recording's blocks and passes don't show of `frame`, that of the node's own
    camera, as the frame program answered it: how long building its passes took, `pass_list_ms` laying out their list among it;
    `submission ms`, from their request leaving to its reply coming back, and what that went to,
    on the wire, in each part of the engine's handling and blocked on the GPU; how long the engine
    blocked on the GPU for the node since the frame before; how many of the node's frames were on
    the GPU; the bytes of requests the engine has read from the node since it started; the
    program's count of the frame, one it dropped or refused counted too, of its `declarations`, and
    the `value_bytes` the frame laid out for it; the face points the frame drew its live faces
    over; and the time code its camera was drawn at while it plays. A part nobody timed is left
    out."""
    submission_ms = None
    if frame.sent_ns is not None and frame.returned_ns is not None:
        submission_ms = (frame.returned_ns - frame.sent_ns) / 1e6
    for name, value in (
        ("pass building ms", None if frame.building_ms is None else pass_list_ms + frame.building_ms),
        ("submission ms", submission_ms),
        ("submission, on the wire ms", frame.wire_ms),
        ("submission, decoding ms", frame.parent_decode_ms),
        ("submission, resolving bindings ms", frame.binding_resolution_ms),
        ("submission, recording commands ms", frame.cpu_ms_through_the_submit),
        ("submission, other work ms", frame.parent_other_ms),
        ("submission, blocked on the GPU ms", frame.host_waits_on_gpu_work_in_the_submission_ms),
        ("blocked on the GPU since the last frame ms", frame.host_waits_on_gpu_work_ms),
        ("frames on the GPU", frame.frames_in_flight),
        ("bytes of requests to the engine", frame.bytes_of_the_requests_the_engine_read_from_this_helper),
        ("frame program ticks", frame.tick),
        ("frame program declarations", declarations),
        ("frame program value bytes", value_bytes),
        ("face points", face_point_count),
        ("camera time code", time_code),
    ):
        if value is not None:
            performance.report_value(name, value)
