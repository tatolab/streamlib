# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The time each of Scene Render's frames is for, and the timings it reports for the frame."""

from __future__ import annotations

import time

from tatolab.sdk import RuntimeContextLimitedAccess, log, performance

from .scene_render_bent_meshes_posed import BENT_MESHES_PASS
from .scene_render_frame_passes import (
    CARD_LANDING_COPY,
    COPY_OUT,
    GPU_WAIT_TIMING,
    PassesDrawn,
    PassTimesArrivingLater,
)
from .scene_render_pass_names import SURFACES_TIMING


SCENE_RENDER_TIMED_PARTS = (
    "take_up",
    "cards",
    "view and index buffer",
    "frame passes",
    "shadows",
    "card shadows",
    "depth and normals",
    "occlusion",
    "reflections",
    BENT_MESHES_PASS,
    "bounced light",
    "traced shadows",
    "color",
    "anti-aliasing",
    "sharpening",
    "light wrap",
    "tone map",
    "labels",
    "editor view",
    SURFACES_TIMING,
    CARD_LANDING_COPY,
    COPY_OUT,
    GPU_WAIT_TIMING,
)
"""The parts of a frame Scene Render reports a timing for, beside `whole frame`: taking up a
changed scene, taking up the cards' pictures, placing the instanced objects' copies and laying
out the view and its index buffer and taking this frame's targets, drawing the frame's passes in
one submission as the CPU waits on it, the
time the GPU spent on each of those passes by its name (the shadows only in a frame that draws
them again, and each pass's draws of the instanced objects' copies with it) and on the copies
landing the cards' pictures ahead of them and carrying the frame's pictures out after them, and
laying the labels of those copies over the pictures, drawing the editor view, the GPU's time on the passes drawing the surfaces, and how long the frame's submission waited on the
GPU. A node reports at most 24 named timings, `whole frame` among them."""


def time_the_frame_is_for(ctx: RuntimeContextLimitedAccess) -> int:
    """The project time a frame's pictures are stamped with: its tick's, however late the run
    started, as the scene is drawn as it is at that tick."""
    return ctx.time if ctx.tick is None else ctx.tick.time_ns


#: What Scene Render's `record_each_frame` input does.
RECORD_EACH_FRAME_DESCRIPTION = (
    "Write a debug record of each frame drawn to the log: how long it took, how long after the "
    "frame before it began, how long it waited on the GPU, the GPU's time on the passes of each "
    "earlier frame whose times arrive with it, and where its submission's time went: building its "
    "passes, the wire and hand-offs, the engine's decode, resolution, recording and the rest of "
    "its handling, and, as a diagnostic, the bytes the engine has read from the node's socket, and "
    "of the node's requests among them. A playing camera records each frame either way."
)


def the_frames_submission_split(passes: PassesDrawn, pass_list_ms: "float | None") -> "dict[str, float]":
    """Where a frame's submission spent its time, as its record names each part: building its
    passes here (their list and the batch, up to its request leaving), on the wire and in
    hand-offs, the engine's typed decode, its resolution of the bindings, its recording until it
    hands the batch to the queue, and the rest of the engine's handling; the GPU's own execution
    of the frame's passes drawn before, whose times arrived with this submission; and when the
    submission was sent and came back, on the engine's monotonic clock. A part nobody timed is
    left out."""
    split: "dict[str, float]" = {}
    if pass_list_ms is not None and passes.building_ms is not None:
        split["pass_building_ms"] = pass_list_ms + passes.building_ms
    for name, milliseconds in (
        ("wire_ms", passes.wire_ms),
        ("parent_decode_ms", passes.parent_decode_ms),
        ("binding_resolution_ms", passes.binding_resolution_ms),
        ("recording_ms", passes.cpu_ms_through_the_submit),
        ("gpu_execution_ms", passes.gpu_execution_ms),
        ("parent_other_ms", passes.parent_other_ms),
    ):
        if milliseconds is not None:
            split[name] = milliseconds
    if passes.submission_began_ns is not None and passes.submission_ended_ns is not None:
        split["submission_began_ns"] = passes.submission_began_ns
        split["submission_ended_ns"] = passes.submission_ended_ns
    return split


def report_how_the_frame_was_handed_over(passes: PassesDrawn, pass_list_ms: "float | None") -> None:
    """Report what a recording's blocks and passes don't show of a frame: how long building its
    passes took, `submission ms`, from their request leaving to its reply coming back, and what
    that went to, on the wire, in each part of the engine's handling and blocked on the GPU; and
    the frame program's count of the frame, one it dropped or refused counted too, and of its
    declarations. A part nobody timed is left out."""
    split = the_frames_submission_split(passes, pass_list_ms)
    if "submission_began_ns" in split and "submission_ended_ns" in split:
        split["submission_ms"] = (split["submission_ended_ns"] - split["submission_began_ns"]) / 1e6
    for name, part in (
        ("pass building ms", "pass_building_ms"),
        ("submission ms", "submission_ms"),
        ("submission, on the wire ms", "wire_ms"),
        ("submission, decoding ms", "parent_decode_ms"),
        ("submission, resolving bindings ms", "binding_resolution_ms"),
        ("submission, recording commands ms", "recording_ms"),
        ("submission, other work ms", "parent_other_ms"),
    ):
        if part in split:
            performance.report_value(name, split[part])
    for name, count in (
        ("submission, blocked on the GPU ms", passes.host_waits_on_gpu_work_in_the_submission_ms),
        ("frame program ticks", passes.frame_program_tick),
        ("frame program declarations", passes.frame_program_epoch),
    ):
        if count is not None:
            performance.report_value(name, count)


class EachFrameRecorded:
    """The debug record Scene Render writes of each frame it publishes while it is asked to, or
    while its camera plays, so a run's frames can be read back from its log one by one: how
    long the frame took, how long after the frame before it began, how long its submission's
    CPU work and wait on the GPU took, the GPU's time on its passes, and how many face points it
    drew its live faces over, with the time code its camera was drawn at while it plays. Nothing otherwise, as each record crosses to the
    runtime."""

    def __init__(self) -> None:
        self.pass_times = PassTimesArrivingLater()
        """The names of the frame's passes until their GPU times arrive with a later
        submission."""
        self._began_before: "float | None" = None
        self._passes: "PassesDrawn | None" = None
        self._pass_list_ms: "float | None" = None

    def drawn(self, passes: PassesDrawn, passes_began: "float | None" = None) -> None:
        """Report how the frame being drawn's passes were handed over, and note it for the frame's
        record; building their list began at `passes_began`, a `time.perf_counter()`."""
        self._passes = passes
        self._pass_list_ms = (
            None
            if passes_began is None or passes.opened_at is None
            else (passes.opened_at - passes_began) * 1000.0
        )
        report_how_the_frame_was_handed_over(passes, self._pass_list_ms)

    def published(
        self, began: float, time_code: "float | None", record_each_frame: bool, face_point_count: int = 0
    ) -> None:
        """Record the frame that began at `began`, a `time.perf_counter()`, drawn over
        `face_point_count` face points, while `record_each_frame` or while `time_code` says the
        camera plays."""
        began_before, self._began_before = self._began_before, began
        passes, self._passes = self._passes, None
        pass_list_ms, self._pass_list_ms = self._pass_list_ms, None
        if not record_each_frame and time_code is None:
            return
        attributes: "dict[str, float | list[float]]" = {
            "whole_frame_ms": (time.perf_counter() - began) * 1000.0,
            "face_point_count": face_point_count,
        }
        if began_before is not None:
            attributes["frame_period_ms"] = (began - began_before) * 1000.0
        if passes is not None:
            if passes.cpu_ms_through_the_submit is not None:
                attributes["cpu_ms_through_the_submit"] = passes.cpu_ms_through_the_submit
            if passes.gpu_wait_ms is not None:
                attributes["gpu_wait_ms"] = passes.gpu_wait_ms
            gpu_ms = passes.gpu_ms_of_the_latest_frame
            if gpu_ms is not None:
                attributes["gpu_ms"] = gpu_ms
            if passes.gpu_ms_of_the_frames_before_the_latest:
                attributes["gpu_ms_of_the_frames_before_the_latest"] = list(
                    passes.gpu_ms_of_the_frames_before_the_latest
                )
            attributes.update(the_frames_submission_split(passes, pass_list_ms))
            for name, count in (
                ("bytes_the_engine_read_from_this_helper", passes.bytes_the_engine_read_from_this_helper),
                (
                    "bytes_of_the_requests_the_engine_read_from_this_helper",
                    passes.bytes_of_the_requests_the_engine_read_from_this_helper,
                ),
                ("host_waits_on_gpu_work_ms", passes.host_waits_on_gpu_work_ms),
                (
                    "host_waits_on_gpu_work_in_the_submission_ms",
                    passes.host_waits_on_gpu_work_in_the_submission_ms,
                ),
                ("frames_in_flight", passes.frames_in_flight),
                ("frame_program_tick", passes.frame_program_tick),
                ("frame_program_epoch", passes.frame_program_epoch),
                ("frame_program_value_bytes", passes.frame_program_value_bytes),
            ):
                if count is not None:
                    attributes[name] = count
        if time_code is not None:
            attributes["time_code"] = time_code
        log.debug("Scene Render drew a frame", **attributes)
