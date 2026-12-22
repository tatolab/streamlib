# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""TAT-1166 experiment: a node running one synthetic load beside the render."""

from __future__ import annotations

import os
import time
from collections.abc import Callable
from typing import Annotated

from tatolab.sdk import (
    Description, Input, InputPin, Label, RuntimeContextFullAccess, RuntimeContextLimitedAccess,
    StreamDelivery, Texture, log, monotonic_now_ns, node,
)

from .inference_paced_around_the_render import InferencePacedAroundTheRender
from .tat_1166_gpu_turn import GpuTurn
from .tat_1166_loads import load_of

CALL_NS = 250_000_000


@node(execution="reactive")
def SyntheticLoad(
    *,
    video: InputPin[Annotated[Texture, StreamDelivery("newest"), Description("Frames that wake it"), Label("Video")]],
    kind: Input[Annotated[str, Description("A, B, C or D"), Label("Kind")]] = Input("A"),
    how: Input[Annotated[str, Description("unpaced, paced, chunked or locked"), Label("How")]] = Input("unpaced"),
    label: Input[Annotated[str, Description("Tells two loads of one kind apart"), Label("Label")]] = Input(""),
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Steps back to back for a quarter of a second each time a frame wakes it, so with frames always
    waiting it never idles; `paced` gives up its call when the pacer says to skip, as the model nodes do."""
    import torch

    # Made on the first frame, as a node's body cannot read its inputs.
    name, load, lock, pacer = "", None, None, None
    # Chunked: how long each chunk last took, start to synchronize, as a running mean from its own runs.
    expected_ns: "list[float]" = []
    next_chunk, step_began, step_waited = 0, 0, 0
    spans: "list[str]" = []

    def make_the_load() -> None:
        nonlocal name, load, lock, pacer, expected_ns
        name = f"load {kind.get()}{label.get()}"
        load, lock, pacer = load_of(kind.get()), GpuTurn(name), InferencePacedAroundTheRender(name)
        expected_ns = [0.0] * len(load.chunks)
        for _ in range(8):
            for index, chunk in enumerate(load.chunks):
                chunk_began = monotonic_now_ns()
                chunk()
                torch.cuda.synchronize()
                expected_ns[index] = float(monotonic_now_ns() - chunk_began)
        log.info(f"TAT-1166 {name} ready on {torch.cuda.get_device_name()}, {len(load.chunks)} chunks")

    def may_start(frame_ctx: RuntimeContextLimitedAccess, takes_ns: float, anyway: bool, until_ns: int) -> bool:
        """Wait until the renders' published work is done and `takes_ns` fits before the next is due; with
        `anyway`, once one frame of the render went by without it fitting, only until the work is done."""
        first_seen: "int | None" = None
        while True:
            renders, now = frame_ctx.render_submissions, monotonic_now_ns()
            if renders is None or renders.submissions_published == 0:
                return True
            cadence = renders.newest_render_cadence_ns
            if cadence > 0 and now - renders.newest_submitted_at_ns > 3 * cadence:
                return True
            if first_seen is None:
                first_seen = renders.submissions_published
            if now >= renders.gpu_free_of_the_renders_at_ns:
                if now + takes_ns <= renders.newest_submitted_at_ns + cadence:
                    return True
                if anyway and renders.submissions_published > first_seen:
                    return True
            if now >= until_ns:
                return False
            left = renders.gpu_free_of_the_renders_at_ns - now
            time.sleep(left / 1e9 if left > 0 else 0.0002)

    def chunks_for_one_call(frame_ctx: RuntimeContextLimitedAccess, mode: str) -> None:
        nonlocal next_chunk, step_began, step_waited, spans
        until_ns = monotonic_now_ns() + CALL_NS
        while monotonic_now_ns() < until_ns:
            asked = monotonic_now_ns()
            started = may_start(frame_ctx, expected_ns[next_chunk], mode == "chunked-anyway", until_ns)
            chunk_began = monotonic_now_ns()
            step_waited += chunk_began - asked
            if not started:
                log.debug("TAT-1166 held", model=name, chunk=next_chunk, expected_ns=int(expected_ns[next_chunk]))
                return
            if next_chunk == 0:
                step_began = chunk_began
            load.chunks[next_chunk]()
            torch.cuda.synchronize()
            ended = monotonic_now_ns()
            expected_ns[next_chunk] += 0.1 * (ended - chunk_began - expected_ns[next_chunk])
            spans.append(f"{chunk_began}:{ended}")
            next_chunk = (next_chunk + 1) % len(load.chunks)
            if next_chunk == 0:
                log.debug(
                    "TAT-1166 inference", model=name, how=mode, pid=os.getpid(), asked_ns=step_began, held_ns=step_began,
                    began_ns=step_began, synced_ns=ended, frame_ns=step_began, chunk_waits_ns=step_waited,
                    chunk_spans=" ".join(spans), allocated=torch.cuda.max_memory_allocated(), reserved=torch.cuda.memory_reserved(),
                )
                step_waited, spans = 0, []

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        if video.read() is None:
            return
        if load is None:
            make_the_load()
        mode, call_began = how.get(), monotonic_now_ns()
        if mode.startswith("chunked"):
            chunks_for_one_call(frame_ctx, mode)
            return
        while monotonic_now_ns() - call_began < CALL_NS:
            asked = monotonic_now_ns()
            if mode == "paced" and not pacer.wait_for_the_turn_of_an_inference(frame_ctx, True):
                return
            if mode == "locked":
                lock.ask("locked")
            began = monotonic_now_ns()
            for chunk in load.chunks:
                chunk()
            torch.cuda.synchronize()
            synced = monotonic_now_ns()
            lock.release()
            log.debug(
                "TAT-1166 inference", model=name, how=mode, pid=os.getpid(), asked_ns=asked,
                held_ns=lock.held_ns if mode == "locked" else asked, began_ns=began, synced_ns=synced, frame_ns=began,
                chunk_waits_ns=0, chunk_spans="", allocated=torch.cuda.max_memory_allocated(), reserved=torch.cuda.memory_reserved(),
            )

    return each_frame
