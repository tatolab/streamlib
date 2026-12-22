# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A model node's inference paced around the project's renders, so the GPU time a render takes
holds while the model runs.

A model runs in torch, beside the engine's queues rather than on them, so nothing on the GPU
orders it against a render: run at the same moment, the GPU shares itself between the two and
the render's frame stretches. So each inference waits for its turn: until the GPU is free of the
renders' newest submission, and, when too little of the render's frame is left before its next
submission, until that one is done too. A frame that finds the render behind, its frames piling
up on the GPU, is skipped, though never two in a row, so the model keeps running whatever the
render does. A project whose clock steps, a stepped one or a scaled one above 1x, waits for the
model at each step, so there every frame is inferred at once and none is skipped.
"""

from __future__ import annotations

import time
from dataclasses import dataclass
from typing import Protocol

from tatolab.sdk import ProjectClockReading, RenderSubmissionsReading, log, monotonic_now_ns

__all__ = ["InferencePacedAroundTheRender", "InferenceTurn", "the_inference_s_turn"]

#: Of a render's frame, the least left before its next submission for an inference to start in;
#: with less left, it waits for that submission to be done.
LEAST_SHARE_OF_THE_RENDER_S_FRAME_AN_INFERENCE_STARTS_IN = 0.5

#: Of a render's frame, the longest one inference waits for its turn in all.
LONGEST_AN_INFERENCE_WAITS_IN_THE_RENDER_S_FRAMES = 2

#: A render whose newest submission is older than this many of its frames has stopped, and an
#: inference no longer waits for it.
FRAMES_AFTER_WHICH_A_SILENT_RENDER_HAS_STOPPED = 3

#: How long an inference waits for a submission of the render's that is late before it asks
#: again.
MOMENT_AN_INFERENCE_WAITS_FOR_A_LATE_SUBMISSION_NS = 1_000_000

#: The message of the debug record of a frame a model skipped because the render ran behind.
FRAME_SKIPPED_RECORD_MESSAGE = "A model skipped a frame while the render ran behind"


class ReadsTheRenderSubmissions(Protocol):
    """What an inference's wait reads the project's clock and renders through: a node's context."""

    @property
    def project_clock(self) -> "ProjectClockReading": ...

    @property
    def render_submissions(self) -> "RenderSubmissionsReading | None": ...


@dataclass(frozen=True)
class InferenceTurn:
    """Whether an inference runs now, waits until `wait_until_ns` and asks again, or skips its
    frame."""

    wait_until_ns: "int | None" = None
    skip_the_frame: bool = False

    @property
    def runs_now(self) -> bool:
        return self.wait_until_ns is None and not self.skip_the_frame


RUN_NOW = InferenceTurn()


def the_inference_s_turn(
    renders: "RenderSubmissionsReading | None", now_ns: int, skipped_the_frame_before: bool
) -> InferenceTurn:
    """An inference's turn at `now_ns`, on the clock `monotonic_now_ns` reads, with `renders` as
    the engine last published them and `skipped_the_frame_before` saying whether the model
    skipped its frame before.

    It runs now where no render submits; it skips its frame while the render runs behind, its
    frames piling up on the GPU or one taking the GPU longer than the render's frame, unless it
    skipped the frame before; it waits until the GPU is free of the renders; and, with too little
    of the render's frame left before its next submission, until that one is done too, asking
    again a moment later while that submission is late."""
    if renders is None or renders.submissions_published == 0:
        return RUN_NOW
    cadence_ns = renders.newest_render_cadence_ns
    if cadence_ns > 0 and (
        now_ns - renders.newest_submitted_at_ns
        > FRAMES_AFTER_WHICH_A_SILENT_RENDER_HAS_STOPPED * cadence_ns
    ):
        return RUN_NOW
    runs_behind = renders.frames_in_flight_at_the_newest > 1 or (
        cadence_ns > 0
        and renders.gpu_free_of_the_renders_at_ns - renders.newest_submitted_at_ns > cadence_ns
    )
    if runs_behind and not skipped_the_frame_before:
        return InferenceTurn(skip_the_frame=True)
    if now_ns < renders.gpu_free_of_the_renders_at_ns:
        return InferenceTurn(wait_until_ns=renders.gpu_free_of_the_renders_at_ns)
    if cadence_ns <= 0:
        return RUN_NOW
    next_submission_due_at_ns = renders.newest_submitted_at_ns + cadence_ns
    if (
        next_submission_due_at_ns - now_ns
        < LEAST_SHARE_OF_THE_RENDER_S_FRAME_AN_INFERENCE_STARTS_IN * cadence_ns
    ):
        next_submission_done_at_ns = next_submission_due_at_ns + renders.newest_gpu_execution_ns
        return InferenceTurn(
            wait_until_ns=max(
                next_submission_done_at_ns,
                now_ns + MOMENT_AN_INFERENCE_WAITS_FOR_A_LATE_SUBMISSION_NS,
            )
        )
    return RUN_NOW


def the_longest_an_inference_waits_ns(renders: "RenderSubmissionsReading") -> int:
    """How long an inference waits for its turn at most, with `renders` as it began waiting:
    `LONGEST_AN_INFERENCE_WAITS_IN_THE_RENDER_S_FRAMES` of the render's frames. Before the
    render's cadence is known, on its first submission, the wait is as long as the GPU is
    expected to take on what the renders submitted: the render's GPU time where it is known,
    otherwise how far past the newest submission the GPU is expected to be busy; with neither,
    the inference does not wait."""
    if renders.newest_render_cadence_ns > 0:
        return LONGEST_AN_INFERENCE_WAITS_IN_THE_RENDER_S_FRAMES * renders.newest_render_cadence_ns
    if renders.newest_gpu_execution_ns > 0:
        return renders.newest_gpu_execution_ns
    return max(0, renders.gpu_free_of_the_renders_at_ns - renders.newest_submitted_at_ns)


class InferencePacedAroundTheRender:
    """One model node's inferences, each held for its turn around the project's renders."""

    def __init__(self, model: str) -> None:
        self.model = model
        self.skipped_the_frame_before = False

    def wait_for_the_turn_of_an_inference(
        self, ctx: ReadsTheRenderSubmissions, record_each_inference: bool
    ) -> bool:
        """Wait for the next inference's turn around the project's renders; `False` when the
        frame is to be skipped. A wait asks again each time it ends, as the renders have
        submitted meanwhile, and ends at the latest `LONGEST_AN_INFERENCE_WAITS_IN_THE_RENDER_S_FRAMES`
        of the render's frames after it began, or as `the_longest_an_inference_waits_ns` says
        while the render's cadence is not known yet. On a clock that steps, the turn is now: what
        a step gives may not depend on how busy the GPU was."""
        if ctx.project_clock.step_ns is not None:
            self.skipped_the_frame_before = False
            return True
        began_ns = monotonic_now_ns()
        longest_wait_until_ns: "int | None" = None
        while True:
            renders = ctx.render_submissions
            now_ns = monotonic_now_ns()
            turn = the_inference_s_turn(renders, now_ns, self.skipped_the_frame_before)
            if turn.skip_the_frame:
                self.skipped_the_frame_before = True
                if record_each_inference:
                    log.debug(FRAME_SKIPPED_RECORD_MESSAGE, model=self.model, at_ns=now_ns)
                return False
            if longest_wait_until_ns is None and renders is not None:
                longest_wait_until_ns = began_ns + the_longest_an_inference_waits_ns(renders)
            if (
                turn.wait_until_ns is None
                or longest_wait_until_ns is None
                or now_ns >= longest_wait_until_ns
            ):
                self.skipped_the_frame_before = False
                return True
            time.sleep(max(0, min(turn.wait_until_ns, longest_wait_until_ns) - now_ns) / 1e9)
