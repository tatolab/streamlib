# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How much a frame hands the GPU to draw, reported beside its passes, so that two recordings of a
scene can be told to have drawn as much."""

from __future__ import annotations

from typing import Any, Sequence

from tatolab.sdk import performance

from .scene_render_frame_program import FramePlan
from .scene_render_in_view import RangesInView
from .scene_render_shadow_tiles import TilesInTurns


def draw_calls_and_triangles(plan: FramePlan, in_view: "Sequence[RangesInView | TilesInTurns]") -> "tuple[int, int]":
    """The draws the GPU is handed for the passes of `plan` that run this frame, and the triangles they
    draw, a triangle drawn by several passes or as several copies counted each time. A pass drawing
    ranges makes the draws, of the triangles, those of `in_view` that wrote them left in."""
    ranges_of = {id(ranges.buffer): ranges for ranges in in_view if ranges.buffer is not None}
    draw_calls = triangles = 0
    for each in plan.passes:
        if each.kernel is None or "group_count" in each.arguments:
            continue  # It builds a scene's meshes, or dispatches a compute kernel.
        if each.enabled_by is not None and not plan.enabled.get(each.enabled_by, True):
            continue
        drawn = each.arguments
        if "draw_counts" in drawn:
            drawn = {**drawn, **drawn["draw_counts"].counts}
        ranges = ranges_of.get(id(drawn.get("index_ranges")))
        if ranges is not None:
            draws, corners = ranges.draws_and_indices(drawn["first_range"], drawn["range_count"])
        else:
            draws = 1
            corners = drawn["index_count"] if "index_count" in drawn else drawn.get("vertex_count", 0)
        draw_calls += draws
        triangles += corners // 3 * drawn.get("instance_count", 1)
    return draw_calls, triangles


def report_what_the_frame_drew(plan: FramePlan, light_count: int, in_view: "Sequence[RangesInView | TilesInTurns]") -> None:
    """Report what the frame `plan` laid out drew for the stage camera's pictures, the editor view's own
    draws left out, lit by `light_count` lights."""
    draw_calls, triangles = draw_calls_and_triangles(plan, in_view)
    performance.report_value("triangles", triangles)
    performance.report_value("lights", light_count)
    performance.report_value("draw calls", draw_calls)
